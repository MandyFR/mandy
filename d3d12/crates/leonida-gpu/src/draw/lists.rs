//! The lists of view slots a stage reads its view tables through with the event memory on: the model's lists of the
//! staged views (its `draw.rs`: `table_lists`, `stage_lists`, `stand`, `list_entry` and what they use), the binds'
//! second part of the port of the views made once per record (`crate::descriptor::stage`; `d3d12/docs/
//! event-memory-gaps.md`, "Views made once per record"). Kept apart from `draw.rs`, which is ours and long; the items
//! are the model's, in its order where it has one. With the event memory off nothing here runs: ours makes a draw's
//! tables itself (`State::tables`) and the lists are the same for every table
//! (`crate::descriptor::host::ListTables`).

use leonida_shader::ResourceType;

use crate::descriptor::View;
use crate::host::HostList;

/// What a later use of a view made readable needs in the same list
/// ([`readable_staged`]'s answer): nothing until the list's refreshes are emptied, for
/// a read ([`Steady::Read`]) or any use ([`Steady::Any`]: a view of
/// nothing); nothing while the
/// list stands, for a read or (`writes`: the fed heap's) any use
/// ([`Steady::Held`]: a copy whose card buffer is the layer's, which the
/// list holds); nothing until a write lock on a buffer object opens, for a
/// read ([`Steady::Object`]); nothing until a texture of the list is
/// written, for a read ([`Steady::Texture`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Steady {
    Read,
    Any,
    Held { writes: bool },
    Object,
    Texture,
}

impl Steady {
    pub(super) fn lasts(self) -> Lasts {
        match self {
            Steady::Read | Steady::Any | Steady::Texture => Lasts::Counts,
            Steady::Held { .. } => Lasts::List,
            Steady::Object => Lasts::Opening,
        }
    }
}

/// How long the work of making an entry's memory readable stands in its
/// list: until the list's bits of the view's kind are
/// emptied (a mirrored copy, a texture); until a write
/// lock on a buffer object opens (a buffer object's copy, whose read under
/// an open lock the list must note, `crate::event_bufobj::opened`); while the
/// list stands (a copy whose card buffer is the layer's, held by the list;
/// a constant view's place; the null slot).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Lasts {
    Counts = 0,
    Opening = 1,
    List = 2,
}

/// How long the work of `readable`'s answer stands; with none, it is owed
/// at every read.
pub(super) fn lasts_of(steady: Option<Steady>) -> Lasts {
    steady.map_or(Lasts::Counts, Steady::lasts)
}

/// What a later use of a buffer view needs, made readable as `kind` through a copy that is only held by a list
/// (`only_held`: its card buffer is the layer's), may be a buffer object's (`uploaded`) and keeps what shaders write
/// (`writes_stay`): the model's answer of `readable` for a buffer view's copy. Shaders' writes through a copy whose
/// writes do not stay are declared at every use.
fn buffer_steady(kind: ResourceType, only_held: bool, uploaded: bool, writes_stay: bool) -> Option<Steady> {
    let declared = kind == ResourceType::Uav && !writes_stay;
    if only_held {
        match (uploaded, declared) {
            (_, true) => None,
            (true, false) => Some(Steady::Object),
            (false, false) => Some(Steady::Held { writes: writes_stay }),
        }
    } else {
        (!declared).then_some(Steady::Read)
    }
}

/// Whether a later read of a texture view in the same list needs nothing until a texture of the list is written
/// ([`Steady::Texture`]): the texture has a host copy (`copy`), the view is no view the title placed (`placed`), no
/// alias's copy (`alias`: a draw between may write its source) and no view of a depth texture (`depth`: a draw between
/// may write it). The model's.
pub(super) fn texture_steady(copy: bool, placed: bool, alias: bool, depth: bool) -> bool {
    copy && !placed && !alias && !depth
}

/// `staged`: the staged view the list took for `view`. What its making
/// resolved is used in place of resolving the view again: a buffer view's
/// copy (`crate::descriptor::stage`'s `Answer`), and the view a placed one
/// stands for (`crate::descriptor::host::TextureUse::placed`: the texture
/// made for its memory or a cast). What is left here is the list's and the
/// command's, as ours' `readable` does it. Returns what a later use of the
/// view in the same list needs ([`Steady`]); none: all of this again.
///
/// The model's `readable`, with ours' work (`super::readable`'s, the same
/// calls, which ours' callers keep): ours asks a texture's host side at
/// each use (its cast, alias and host copy), where the model takes the side
/// its staged view kept (`TextureUse::side`).
pub(super) fn readable_staged(
    list: &HostList,
    kind: ResourceType,
    view: &View,
    staged: Option<&crate::descriptor::stage::Taken>,
) -> Option<Steady> {
    // Diagnostics: a registry texture read with its copy not drained yet, and a texture object of the title's
    // events bound with pages missing at its last fill (the model's, at the start of its `readable`).
    #[cfg(feature = "diagnostics")]
    crate::texevents::picked(view);
    #[cfg(feature = "diagnostics")]
    if let View::Shader(resource, _) = view
        && crate::descriptor::host::is_texture_view(view)
    {
        crate::texevents::drawn_object(*resource as crate::object::This);
    }
    // A view of nothing: nothing to make readable, now or later.
    if crate::descriptor::stage::of_nothing(view) {
        return Some(Steady::Any);
    }
    // A texture view's resolution, kept by its staged view.
    let kept = staged.and_then(crate::descriptor::stage::Taken::texture);
    let fresh_placed;
    let placed = match kept {
        Some(kept) => kept.placed.as_ref(),
        None => {
            fresh_placed = crate::descriptor::host::placed_texture(view);
            fresh_placed.as_ref()
        }
    };
    let view = placed.unwrap_or(view);
    // Buffer views read title memory: their range is copied at submission;
    // what shaders write through unordered access goes back to it after.
    let fresh;
    let copy = match staged.and_then(crate::descriptor::stage::Taken::answer) {
        Some((resolved, _stamp, _range)) => {
            resolved.0.used_again();
            Some(resolved)
        }
        // A view of a texture has no buffer copy.
        None if kept.is_some() => None,
        None => {
            fresh = crate::descriptor::host::buffer_copy(view);
            fresh.as_ref().map(|(copy, address, len)| (copy, *address, *len))
        }
    };
    let mut steady = None;
    if let Some((shadow, address, len)) = copy {
        super::buffer_readable(list, kind, shadow, address, len);
        steady = buffer_steady(kind, shadow.only_held(), shadow.uploaded(), shadow.writes_stay());
    }
    if super::texture_readable(list, kind, view, placed.is_some(), true).1 {
        steady = Some(Steady::Texture);
    }
    steady
}

#[cfg(test)]
#[path = "lists_tests.rs"]
mod tests;
