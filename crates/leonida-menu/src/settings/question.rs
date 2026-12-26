//! Leonida: a question over the game in the menu's look: what is asked, a sentence or two, and the answers one under the
//! other, the picked one filled. The keys that answer stand under them. Without an answer to give it only tells.

use super::*;

/// Sizes at a 1000-line picture, as [`size`]'s.
const WIDTH: f32 = 460.0;
const PAD: f32 = 26.0;
const ANSWER_H: f32 = 40.0;
const ANSWER_GAP: f32 = 8.0;
/// How much larger than the menu's its words and answers are: it is read at once, from a sofa too.
const LARGER: f32 = 1.35;
/// The most lines its sentences take.
const MOST_LINES: usize = 8;

/// The question of `view` ([`MenuView::question`]): its heading is what is asked, its buttons the answers.
pub(super) fn paint(view: &MenuView, s: f32, fonts: &mut Type) -> (Canvas, Footer, Layout) {
    let s = s * LARGER;
    let px = |v: f32| (v * s).round().max(1.0) as u32;
    let [title, body, answer, hint, key] = fonts.atlases([
        (Face::Bold, px(size::FIGURE_PX)),
        (Face::Body, px(size::LABEL_PX)),
        (Face::Bold, px(size::LABEL_PX)),
        (Face::Body, px(size::HINT_PX)),
        (Face::Bold, px(size::KEY_PX)),
    ]);
    let (asked, told) = view.heading.clone().unwrap_or_default();
    let w = (WIDTH * s).round();
    let (left, right) = ((PAD * s).round(), w - (PAD * s).round());
    let titles = wrap_at_most(title, &asked, right - left, 2);
    let lines = if told.is_empty() { Vec::new() } else { wrap_at_most(body, &told, right - left, MOST_LINES) };
    let (title_line, line) = (title.height() as f32, (body.height() as f32 * 1.2).round());
    let (answer_h, answer_gap) = ((ANSWER_H * s).round(), (ANSWER_GAP * s).round());

    // From the top: the pad, what is asked, the sentences, the answers, the keys, the pad.
    let mut y = (PAD * s).round();
    let title_at = y;
    y += titles.len() as f32 * title_line;
    let lines_at = y + (8.0 * s).round();
    if !lines.is_empty() {
        y = lines_at + lines.len() as f32 * line;
    }
    let answers_at = y + (20.0 * s).round();
    let mut keys_at = 0.0;
    if !view.buttons.is_empty() {
        let many = view.buttons.len() as f32;
        keys_at = answers_at + many * answer_h + (many - 1.0) * answer_gap + (18.0 * s).round();
        y = keys_at + (size::KEY * s).round();
    }
    let h = y + (PAD * s).round();

    let mut c = Canvas::new(w as u32, h as u32);
    let mut layout = Layout { size: (w as u32, h as u32), ..Default::default() };
    let all = Rect::new(0.0, 0.0, w, h);
    c.round_rect(all, size::R_WIN * s, ink::with_alpha(ink::GROUND, 250));
    c.outline(all, size::R_WIN * s, 1.0, ink::LINE);
    for (i, text) in titles.iter().enumerate() {
        c.text(title, left, title_at + i as f32 * title_line + title.ascent as f32, text, ink::TEXT);
    }
    let ink = if view.heading_warn { ink::WARN } else { ink::MUTED };
    for (i, text) in lines.iter().enumerate() {
        c.text(body, left, lines_at + i as f32 * line + body.ascent as f32, text, ink);
    }

    for (i, (text, _)) in view.buttons.iter().enumerate() {
        let top = answers_at + i as f32 * (answer_h + answer_gap);
        let b = Rect { x0: left, y0: top, x1: right, y1: top + answer_h };
        let r = size::R_CONTROL * s;
        let picked = view.button == Some(i);
        if picked {
            c.round_rect(b, r, ink::CREAM);
        } else {
            c.round_rect(b, r, if view.hover == Some(Spot::Button(i)) { ink::FIELD_HOVER } else { ink::CARD });
            c.outline(b, r, 1.0, ink::GHOST);
        }
        let text = fit(answer, text, b.w() - 2.0 * size::ROW_PAD * s);
        let x = b.x0 + (b.w() - answer.measure(&text) as f32) / 2.0;
        c.text(answer, x, baseline(answer, b.y0, b.h()), &text, if picked { ink::INK } else { ink::TEXT });
        layout.buttons.push(b);
    }

    // The two keys that answer.
    let mut end = left;
    if !view.buttons.is_empty() {
        let pad = view.device == Device::Pad;
        let (yes, no) = if pad { ("A", "B") } else { ("Enter", "Esc") };
        let word = |english: &'static str| tr_in(view.lang, english).to_owned();
        let cancel = view.way_out.clone().unwrap_or_else(|| word("Close"));
        for (name, does) in [(yes, word("Confirm")), (no, cancel)] {
            let wide = keycap_width(key, s, name) + 7.0 * s + hint.measure(&does) as f32;
            if end + wide > right {
                break;
            }
            let x = keycap(&mut c, key, s, end, keys_at, name, pad) + 7.0 * s;
            c.text(hint, x, baseline(hint, keys_at, size::KEY * s), &does, ink::MUTED);
            end += wide + 20.0 * s;
        }
    }
    (c, Footer { hints_end: end, buttons_left: right }, layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Dots;

    fn asked(answers: &[&str]) -> MenuView {
        MenuView {
            question: true,
            heading: Some(("Quit the game?".into(), "What you did since the last save is lost without one. ".repeat(3))),
            buttons: answers.iter().map(|a| ((*a).to_owned(), ButtonKind::Ghost)).collect(),
            button: (!answers.is_empty()).then_some(0),
            ..Default::default()
        }
    }

    #[test]
    fn each_answer_is_clicked_where_it_is_and_nothing_else_is() {
        for s in [0.5, 1.0, 2.3] {
            let view = asked(&["Save and quit", "Quit without saving", "Cancel"]);
            let (canvas, _, layout) = paint_scaled(&view, s, &mut Type::new(Box::new(Dots)));
            assert_eq!((canvas.w as u32, canvas.h as u32), layout.size, "a card of its own size, not the menu's");
            assert!((canvas.w as f32) < size::WIDTH * s * 0.6 && (canvas.h as f32) < size::HEIGHT * s * 0.8);
            assert_eq!(layout.buttons.len(), 3);
            for (i, b) in layout.buttons.iter().enumerate() {
                assert!(b.x0 > 0.0 && b.x1 < canvas.w as f32 && b.y1 < canvas.h as f32, "inside at {s}");
                assert_eq!(hit(&layout, (b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0), Some(Hit::Button(i)));
            }
            assert!(layout.buttons.windows(2).all(|two| two[0].y1 < two[1].y0), "one under the other");
            assert_eq!(hit(&layout, 3.0, 3.0), None);
        }
    }

    #[test]
    fn what_only_tells_has_no_answer_and_less_room() {
        let mut type_ = Type::new(Box::new(Dots));
        let (asks, _, _) = paint_scaled(&asked(&["Yes", "No"]), 1.0, &mut type_);
        let (tells, _, layout) = paint_scaled(&asked(&[]), 1.0, &mut type_);
        assert!(layout.buttons.is_empty() && tells.h < asks.h);
    }
}
