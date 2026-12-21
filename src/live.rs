//! The compositor draws the shade and the two outline colours. Keep each
//! strip in a stable slot so a moving edge leaves the other edges alone.
use crate::area::{Area, Point};
use std::cell::{Cell, RefCell};
use windows::{
    core::{Interface, Result},
    System::DispatcherQueueController,
    Win32::{
        Foundation::HWND,
        System::WinRT::{
            Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
            DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
        },
    },
    UI::{
        Color,
        Composition::{Compositor, Desktop::DesktopWindowTarget, Visual},
    },
};
use windows_numerics::{Vector2, Vector3};

thread_local! {static ENGINE:RefCell<Option<(Compositor,DispatcherQueueController)>>=const{RefCell::new(None)};}

pub unsafe fn prepare() -> Result<()> {
    let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
        dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_STA,
    })?;
    ENGINE.replace(Some((Compositor::new()?, queue)));
    Ok(())
}
pub fn available() -> bool {
    ENGINE.with_borrow(|value| value.is_some())
}

const BORDER: i32 = 3;
const ACCENT: i32 = 2;
type Strips = [Option<Area>; 4];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Selection {
    Outside,
    Covered,
    Partial(Area),
}

impl Selection {
    fn on_display(bounds: Area, selection: Option<Area>) -> Self {
        // A selection on the adjoining display can still put its outline here.
        let Some(s) = selection.and_then(|s| s.intersection(bounds.grow(BORDER))) else {
            return Self::Outside;
        };
        if s.intersection(bounds) == Some(bounds) {
            Self::Covered
        } else {
            Self::Partial(s)
        }
    }

    fn plan(self, bounds: Area) -> [Strips; 3] {
        const HIDDEN: Strips = [None; 4];
        let shade = [Some(bounds), None, None, None];
        match self {
            Self::Outside => [shade, HIDDEN, HIDDEN],
            Self::Covered => [HIDDEN; 3],
            Self::Partial(s) => {
                let ring = |outer: Area, hole: Area| {
                    [
                        Area {
                            bottom: hole.y,
                            ..outer
                        },
                        Area {
                            y: hole.bottom,
                            ..outer
                        },
                        Area {
                            x: outer.x,
                            right: hole.x,
                            ..hole
                        },
                        Area {
                            x: hole.right,
                            right: outer.right,
                            ..hole
                        },
                    ]
                    .map(|r| r.intersection(bounds))
                };
                let accent = s.grow(ACCENT);
                [
                    s.intersection(bounds)
                        .map_or(shade, |hole| ring(bounds, hole)),
                    ring(s.grow(BORDER), accent),
                    ring(accent, s),
                ]
            }
        }
    }
}

// A sprite starts at the origin with zero size. A zero size also hides it,
// preserving the previous offset for when the strip becomes visible again.
#[derive(Default)]
struct Geometry {
    position: Cell<Point>,
    size: Cell<Point>,
}

impl Geometry {
    fn apply(
        &self,
        rect: Option<Area>,
        move_to: impl FnOnce(Point) -> Result<()>,
        resize: impl FnOnce(Point) -> Result<()>,
    ) -> Result<()> {
        let size = if let Some(r) = rect {
            let pos = (r.x, r.y);
            if pos != self.position.get() {
                move_to(pos)?;
                self.position.set(pos);
            }
            (r.width(), r.height())
        } else {
            (0, 0)
        };
        if size != self.size.get() {
            resize(size)?;
            self.size.set(size);
        }
        Ok(())
    }
}

struct Strip {
    visual: Visual,
    geometry: Geometry,
}

pub struct Layer {
    target: DesktopWindowTarget,
    strips: [[Strip; 4]; 3],
    bounds: Area,
    last: Cell<Option<Selection>>,
}
impl Drop for Layer {
    fn drop(&mut self) {
        let _ = self.target.Close();
    }
}
impl Layer {
    pub unsafe fn new(handle: windows_sys::Win32::Foundation::HWND, area: Area) -> Result<Self> {
        let device = ENGINE.with_borrow(|e| e.as_ref().unwrap().0.clone());
        let desktop: ICompositorDesktopInterop = device.cast()?;
        let target = desktop.CreateDesktopWindowTarget(HWND(handle), false)?;
        let root = device.CreateContainerVisual()?;
        let children = root.Children()?;
        let group = |colour| -> Result<[Strip; 4]> {
            let brush = device.CreateColorBrushWithColor(colour)?;
            let make = || -> Result<Strip> {
                let sprite = device.CreateSpriteVisual()?;
                sprite.SetBrush(&brush)?;
                // SpriteVisual setters query IVisual for every property.
                // Hold that interface once for the lifetime of the layer.
                let visual: Visual = sprite.cast()?;
                children.InsertAtTop(&visual)?;
                Ok(Strip {
                    visual,
                    geometry: Geometry::default(),
                })
            };
            Ok([make()?, make()?, make()?, make()?])
        };
        let strips = [
            group(Color {
                A: 103,
                R: 5,
                G: 12,
                B: 18,
            })?,
            group(Color {
                A: 255,
                R: 12,
                G: 34,
                B: 43,
            })?,
            group(Color {
                A: 255,
                R: 60,
                G: 239,
                B: 206,
            })?,
        ];
        let bounds = area.translated(-area.x, -area.y);
        root.SetSize(Vector2 {
            X: bounds.width() as f32,
            Y: bounds.height() as f32,
        })?;
        let layer = Self {
            target,
            strips,
            bounds,
            last: Cell::new(None),
        };
        layer.update(None)?;
        layer.target.SetRoot(&root)?;
        Ok(layer)
    }

    pub fn update(&self, selection: Option<Area>) -> Result<()> {
        let next = Selection::on_display(self.bounds, selection);
        if self.last.get() == Some(next) {
            return Ok(());
        }
        // If a setter fails, the next reset must reconcile a partial update.
        self.last.set(None);
        for (group, plan) in self.strips.iter().zip(next.plan(self.bounds)) {
            for (strip, rect) in group.iter().zip(plan) {
                strip.geometry.apply(
                    rect,
                    |(x, y)| {
                        strip.visual.SetOffset(Vector3 {
                            X: x as f32,
                            Y: y as f32,
                            Z: 0.0,
                        })
                    },
                    |(w, h)| {
                        strip.visual.SetSize(Vector2 {
                            X: w as f32,
                            Y: h as f32,
                        })
                    },
                )?;
            }
        }
        self.last.set(Some(next));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_strips_match_each_pixel_including_adjacent_borders() {
        let bounds = Area::between((0, 0), (5, 4));
        for left in -4..9 {
            for top in -4..8 {
                for right in left + 1..=9 {
                    for bottom in top + 1..=8 {
                        let r = Area::between((left, top), (right, bottom));
                        let plan = Selection::on_display(bounds, Some(r)).plan(bounds);
                        for group in plan {
                            for part in group.into_iter().flatten() {
                                assert_eq!(part.intersection(bounds), Some(part));
                            }
                        }
                        for y in 0..4 {
                            for x in 0..5 {
                                let pt = (x, y);
                                let counts = plan.map(|group| {
                                    group.iter().flatten().filter(|p| p.contains(pt)).count()
                                });
                                let expected = [
                                    !r.contains(pt),
                                    r.grow(3).contains(pt) && !r.grow(2).contains(pt),
                                    r.grow(2).contains(pt) && !r.contains(pt),
                                ]
                                .map(usize::from);
                                assert_eq!(counts, expected, "{r:?} at {pt:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn skip_displays_when_dragging_outside_or_across_them() {
        let bounds = Area::between((0, 0), (1440, 2560));
        let view = |a, b| Selection::on_display(bounds, Some(Area::between(a, b)));
        assert_eq!(view((-220, -5), (-3, 170)), Selection::Outside);
        assert_eq!(view((-22, -40), (1700, 2600)), Selection::Covered);
        assert_eq!(view((0, 0), (1440, 2560)), Selection::Covered);
        assert_eq!(view((-98, 20), (77, 140)), view((-2500, 20), (77, 140)));
        assert_ne!(view((-98, 20), (-2, 140)), Selection::Outside);
        assert_eq!(Selection::Covered.plan(bounds), [[None; 4]; 3]);
    }

    #[test]
    fn only_write_changed_visual_properties() {
        let bounds = Area::between((0, 0), (1920, 1080));
        let strips: [[Geometry; 4]; 3] = Default::default();
        let writes = |selection| {
            let mut moves = 0;
            let mut sizes = 0;
            let plan = Selection::on_display(bounds, selection).plan(bounds);
            for (group, parts) in strips.iter().zip(plan) {
                for (strip, rect) in group.iter().zip(parts) {
                    strip
                        .apply(
                            rect,
                            |_| {
                                moves += 1;
                                Ok(())
                            },
                            |_| {
                                sizes += 1;
                                Ok(())
                            },
                        )
                        .unwrap();
                }
            }
            (moves, sizes)
        };
        let from = Some(Area::between((20, 30), (50, 70)));
        let horizontal = Some(Area::between((20, 30), (51, 70)));
        assert_eq!(writes(None), (0, 1));
        assert_eq!(writes(Some(Area::between((-30, 20), (-10, 31)))), (0, 0));
        writes(from);
        assert_eq!(writes(from), (0, 0));
        assert_eq!(writes(horizontal), (3, 5));
        assert_eq!(writes(Some(bounds)), (0, 12));
        assert_eq!(writes(Some(bounds.grow(100))), (0, 0));
        assert_eq!(writes(None), (0, 1));
    }
}
