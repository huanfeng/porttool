//! 列表表头的列宽拖动手柄。
//!
//! 列表是手写的行布局（不是 `Element::table`，windui 内置的列宽拖动用不上），所以按
//! windui 自己 `split` 的思路做：每一列的宽度权重存在一个 `Signal<Vec<f32>>` 里，表头单元格和
//! 每条数据行的对应单元格都经 `weight_when` 读它——拖动只改信号并请求重排，不重建任何行。
//! 手柄夹在表头相邻两列之间，占 [`GAP`] 宽（正好是数据行里列与列的间距，对齐不变）。
//!
//! 拖动只在相邻两列间转移权重、总和不变，所以列表始终撑满、不出横向滚动。

use windui::core::{EventCtx, Widget};
use windui::event::{CursorShape, Event, MouseButton, PointerKind};
use windui::geometry::{Rect, Size};
use windui::prelude::*;
use windui::render::{Canvas, Paint};
use windui::style::Style;
use windui::text::TextEngine;

/// 列与列之间的间距，也是手柄的宽度（命中区）。
pub const GAP: i32 = 12;
/// 每列拖动后至少保留的像素宽度。
const MIN_PX: i32 = 48;
/// 手柄高度（表头单元格的文字高度附近；表头行里竖直居中）。
const HANDLE_H: i32 = 24;

/// 把 `dx` 像素从右列转给左列：返回两列新的权重（总和不变）。
/// `px_*` 是拖动开始时两列的实际像素宽，权重按像素比例换算；任一列不会窄过 [`MIN_PX`]。
fn redistribute(w_l: f32, w_r: f32, px_l: i32, px_r: i32, dx: i32) -> (f32, f32) {
    let total_px = px_l + px_r;
    if total_px <= MIN_PX * 2 {
        return (w_l, w_r);
    }
    let new_l = (px_l + dx).clamp(MIN_PX, total_px - MIN_PX);
    let w_total = w_l + w_r;
    let left = w_total * new_l as f32 / total_px as f32;
    (left, w_total - left)
}

struct Drag {
    x0: i32,
    px_l: i32,
    px_r: i32,
    w_l: f32,
    w_r: f32,
}

pub struct ColResize {
    weights: Signal<Vec<f32>>,
    defaults: Vec<f32>,
    /// 左右两列在权重向量里的下标
    left: usize,
    right: usize,
    /// 手柄右边、右列之前隔着几个固定宽度的节点（如「状态」列）
    hops: usize,
    drag: Option<Drag>,
    hover: bool,
}

impl ColResize {
    pub fn new(weights: Signal<Vec<f32>>, defaults: Vec<f32>, left: usize, right: usize, hops: usize) -> Self {
        Self { weights, defaults, left, right, hops, drag: None, hover: false }
    }

    /// 手柄的元素：固定宽、固定高，交给表头行竖直居中。
    pub fn element(self) -> Element {
        Element::leaf().widget(self).width(GAP).height(HANDLE_H)
    }
}

impl Widget for ColResize {
    fn measure(&self, _avail: Size, _style: &Style, _text: &mut dyn TextEngine) -> Size {
        Size::new(GAP, HANDLE_H)
    }

    fn paint(
        &self,
        bounds: Rect,
        _content: Rect,
        _focused: bool,
        enabled: bool,
        canvas: &mut dyn Canvas,
        _style: &Style,
    ) {
        let th = windui::theme::current();
        let active = enabled && (self.drag.is_some() || self.hover);
        // 平时一条淡淡的短竖线，提示这里能拖；悬停 / 拖动时变成强调色的 2px 线
        let (color, w, h) = if active {
            (th.table.resize_line(&th.palette), 2, bounds.h)
        } else {
            (th.palette.divider, 1, bounds.h / 2)
        };
        let x = bounds.x + (bounds.w - w) / 2;
        let y = bounds.y + (bounds.h - h) / 2;
        canvas.fill_rect(x as f32, y as f32, w as f32, h as f32, &Paint::fill(color));
    }

    fn on_event(&mut self, ctx: &mut EventCtx, ev: &Event) -> bool {
        let Event::Pointer(p) = ev else {
            return false;
        };
        match p.kind {
            PointerKind::Enter => {
                self.hover = true;
                ctx.mark_dirty();
                true
            }
            PointerKind::Leave => {
                self.hover = false;
                ctx.mark_dirty();
                true
            }
            // 双击：恢复默认列宽
            PointerKind::Down if p.button == MouseButton::Left && p.click_count >= 2 => {
                if !self.defaults.is_empty() {
                    self.weights.set(self.defaults.clone());
                    ctx.mark_layout_dirty();
                }
                true
            }
            PointerKind::Down if p.button == MouseButton::Left => {
                // 开始拖动时量一次两侧列的像素宽，之后只按指针位移换算
                let me = ctx.id();
                let tree = ctx.tree_mut();
                let siblings = tree.get(me).and_then(|n| n.parent).and_then(|pid| {
                    let kids = &tree.get(pid)?.children;
                    let at = kids.iter().position(|k| *k == me)?;
                    let l = *kids.get(at.checked_sub(1)?)?;
                    let r = *kids.get(at + 1 + self.hops)?;
                    Some((l, r))
                });
                let Some((l, r)) = siblings else { return true };
                let (px_l, px_r) = (tree.abs_bounds(l).w, tree.abs_bounds(r).w);
                let (w_l, w_r) = self
                    .weights
                    .with(|w| (w.get(self.left).copied().unwrap_or(1.0), w.get(self.right).copied().unwrap_or(1.0)));
                self.drag = Some(Drag { x0: p.pos.x, px_l, px_r, w_l, w_r });
                ctx.capture();
                ctx.mark_dirty();
                true
            }
            PointerKind::Move if self.drag.is_some() => {
                let d = self.drag.as_ref().unwrap();
                let (wl, wr) = redistribute(d.w_l, d.w_r, d.px_l, d.px_r, p.pos.x - d.x0);
                let changed = self.weights.with(|w| {
                    w.get(self.left).copied() != Some(wl) || w.get(self.right).copied() != Some(wr)
                });
                if changed {
                    let (l, r) = (self.left, self.right);
                    self.weights.update(|w| {
                        if let Some(x) = w.get_mut(l) {
                            *x = wl;
                        }
                        if let Some(x) = w.get_mut(r) {
                            *x = wr;
                        }
                    });
                    // 权重变了要重排；信号写入只保证重绘
                    ctx.mark_layout_dirty();
                }
                true
            }
            PointerKind::Up if self.drag.is_some() => {
                self.drag = None;
                ctx.release_capture();
                ctx.mark_dirty();
                true
            }
            _ => false,
        }
    }

    fn cursor(&self) -> CursorShape {
        CursorShape::SizeWE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_right_widens_left_and_keeps_total() {
        let (l, r) = redistribute(2.0, 3.0, 200, 300, 100);
        assert!((l + r - 5.0).abs() < 1e-4);
        // 左列 300px / 总 500px
        assert!((l - 3.0).abs() < 1e-4);
    }

    #[test]
    fn neither_column_gets_narrower_than_min() {
        let (l, r) = redistribute(1.0, 1.0, 200, 200, 10_000);
        assert!((r / (l + r) - MIN_PX as f32 / 400.0).abs() < 1e-4);
        let (l, r) = redistribute(1.0, 1.0, 200, 200, -10_000);
        assert!((l / (l + r) - MIN_PX as f32 / 400.0).abs() < 1e-4);
    }

    #[test]
    fn too_narrow_pair_is_left_alone() {
        assert_eq!(redistribute(1.0, 2.0, 40, 50, 20), (1.0, 2.0));
    }
}
