//! Tests of the lists of view slots (`super`).

use super::{Lasts, Steady, buffer_steady, lasts_of, texture_steady};
use leonida_shader::ResourceType;

/// A read through a copy refreshed for the list stands until the list's refreshes are emptied; unordered access
/// through it is declared at every use. A copy the list only holds stands while the list does (its writes too where
/// they stay, the fed heap); a buffer object's stands until a write lock opens, its unordered access declared at every
/// use as any copy's whose writes do not stay.
#[test]
fn a_buffer_views_answer_follows_its_copy() {
    use ResourceType::{Cbv, Srv, Uav};
    for kind in [Srv, Cbv] {
        assert_eq!(buffer_steady(kind, false, false, false), Some(Steady::Read), "{kind:?}: a refreshed copy");
        assert_eq!(buffer_steady(kind, true, false, false), Some(Steady::Held { writes: false }), "{kind:?}: held");
        assert_eq!(buffer_steady(kind, true, false, true), Some(Steady::Held { writes: true }), "{kind:?}: the fed heap");
        assert_eq!(buffer_steady(kind, true, true, false), Some(Steady::Object), "{kind:?}: a buffer object's");
    }
    assert_eq!(buffer_steady(Uav, false, false, false), None, "declared at every use");
    assert_eq!(buffer_steady(Uav, true, false, false), None, "held, its writes declared at every use");
    assert_eq!(buffer_steady(Uav, true, true, false), None, "a buffer object's, its writes declared");
    assert_eq!(buffer_steady(Uav, true, false, true), Some(Steady::Held { writes: true }), "the fed heap's writes stay");
}

/// A texture's read stands until a texture of the list is written, unless the view is one the title placed, an
/// alias's copy or a view of a depth texture; with no host copy there is nothing that stands.
#[test]
fn a_texture_read_stands_but_for_placed_alias_and_depth() {
    assert!(texture_steady(true, false, false, false));
    assert!(!texture_steady(false, false, false, false), "no host copy");
    assert!(!texture_steady(true, true, false, false), "a view the title placed");
    assert!(!texture_steady(true, false, true, false), "an alias's copy");
    assert!(!texture_steady(true, false, false, true), "a depth texture");
}

/// How long each answer's work stands, and with no answer: until the counts move (owed at every read).
#[test]
fn each_answer_lasts_as_its_kind() {
    assert_eq!(Steady::Read.lasts(), Lasts::Counts);
    assert_eq!(Steady::Any.lasts(), Lasts::Counts);
    assert_eq!(Steady::Texture.lasts(), Lasts::Counts);
    assert_eq!(Steady::Held { writes: false }.lasts(), Lasts::List);
    assert_eq!(Steady::Held { writes: true }.lasts(), Lasts::List);
    assert_eq!(Steady::Object.lasts(), Lasts::Opening);
    assert_eq!(lasts_of(None), Lasts::Counts);
    assert_eq!(lasts_of(Some(Steady::Object)), Lasts::Opening);
    assert_eq!(lasts_of(Some(Steady::Held { writes: false })), Lasts::List);
}

/// A view of nothing (the title's null views) needs nothing now or later, whatever its kind, and the list records
/// nothing for it.
#[test]
fn a_view_of_nothing_is_ready_for_any_use() {
    let Some(host) = crate::host::host() else {
        return; // no host GPU
    };
    let list = host.new_list().expect("a host list");
    for (view, kind) in [
        (crate::descriptor::View::Shader(0, None), ResourceType::Srv),
        (crate::descriptor::View::Unordered(0, 0, None), ResourceType::Uav),
    ] {
        assert_eq!(super::readable_staged(&list, kind, &view, None), Some(Steady::Any), "{view:?}");
    }
    assert!(!list.has_recorded_work());
    list.close();
}
