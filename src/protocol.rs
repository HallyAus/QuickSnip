//! Windows passes the URL as data after the fixed --screenclip argument.
//! Only interactive rectangular screenshots belong to QuickSnip.
use windows::{
    core::{Result, HSTRING},
    Foundation::Uri,
    System::{Launcher, LauncherOptions},
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Select,
    Microsoft,
    Reject,
}

fn route(input: &str) -> Action {
    let Some((scheme, rest)) = input.split_once(':') else {
        return Action::Reject;
    };
    if !scheme.eq_ignore_ascii_case("ms-screenclip")
        || input
            .chars()
            .any(|c| c.is_control() || c == '"' || c == '\\')
    {
        return Action::Reject;
    }
    let rest = rest.to_ascii_lowercase();
    let (path, query) = rest.split_once('?').unwrap_or((&rest, ""));
    if !matches!(path.trim_matches('/'), "" | "capture" | "capture/image") {
        return Action::Microsoft;
    }
    for value in query.split('&') {
        match value {
            ""
            | "rectangle"
            | "clippingmode=rectangle"
            | "type=screenshot"
            | "type=image"
            | "enabledmodes=rectanglesnip" => {}
            tag if tag.starts_with("source=") => {}
            _ => return Action::Microsoft,
        }
    }
    Action::Select
}

fn forward(input: &str) -> Result<bool> {
    let uri = Uri::CreateUri(&HSTRING::from(input))?;
    let options = LauncherOptions::new()?;
    // Target the Microsoft package explicitly. Opening the scheme generically
    // would send the launch straight back to the selected default.
    options.SetTargetApplicationPackageFamilyName(&HSTRING::from(
        "Microsoft.ScreenSketch_8wekyb3d8bbwe",
    ))?;
    Launcher::LaunchUriWithOptionsAsync(&uri, &options)?.join()
}

/// Return true only if the local selection tool should open. Do not pass
/// untrusted parameters through to the command parser or a command shell.
pub fn select(input: &str) -> std::result::Result<bool, &'static str> {
    match route(input) {
        Action::Select => Ok(true),
        Action::Reject => Ok(false),
        Action::Microsoft => {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
                .map_err(|_| "Could not initialise Windows for Snipping Tool.")?;
            let opened = forward(input).unwrap_or(false);
            unsafe { RoUninitialize() };
            if !opened {
                return Err("Open Microsoft Snipping Tool directly for this type of capture.");
            }
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_snips_use_quicksnip() {
        for url in [
            "ms-screenclip:",
            "ms-screenclip://",
            "MS-SCREENCLIP://?source=HotKey",
            "ms-screenclip:///?source=PrintScreen",
            "ms-screenclip:capture?clippingMode=Rectangle",
            "ms-screenclip://capture/image?rectangle&enabledModes=RectangleSnip",
        ] {
            assert_eq!(route(url), Action::Select, "{url}");
        }
    }
    #[test]
    fn keep_other_modes_with_the_microsoft_package() {
        for url in [
            "ms-screenclip://capture/video",
            "ms-screenclip://?source=HotKey&type=recording",
            "ms-screenclip://?type=textExtractor",
            "ms-screenclip:capture?clippingMode=Window",
            "ms-screenclip://discover",
            "ms-screenclip://capture/image?freeform",
            "ms-screenclip://capture/image?rectangle&redirect-uri=example://response",
        ] {
            assert_eq!(route(url), Action::Microsoft, "{url}");
        }
    }
    #[test]
    fn reject_malformed_launches() {
        for arg in [
            "",
            "--quit",
            "file:///x",
            "other://capture",
            "ms-screenclip:\" --quit",
            "ms-screenclip:\n",
        ] {
            assert_eq!(route(arg), Action::Reject);
        }
    }
}
