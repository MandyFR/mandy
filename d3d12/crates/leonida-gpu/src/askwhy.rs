//! Diagnostics: who asks for a refresh of a host copy, and what the title's call declares the reader may read
//! (`LEONIDA_EVENT_MEMORY=check` names the kind of each range a list's binds read: `crate::heapfeed::Reads`).
//! Every caller of `Shadow::refresh` and `HostList::defer_refresh` gives an [`Ask`]. Outside diagnostics builds
//! [`Ask`] is zero-sized, so that the callers need no conditions.
//!
//! Only the asker's kind and size are here. The model's report on top of it (per unit of a submission's batch: the
//! reservation of its span, the bytes said written, the creations at the start of each copy, 39 KB) is not ported;
//! it reads our regions and wcheap registry in ways ours does not offer.

#![cfg_attr(not(feature = "diagnostics"), allow(dead_code))]

/// Who scheduled a refresh of a host copy.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub(crate) enum Who {
    /// A root shader resource view the engine's setter gave a size.
    RootSrvSized,
    /// A root shader resource view without one.
    RootSrv,
    RootCbv,
    RootUav,
    Vertex,
    Index,
    /// A view in a descriptor table, by kind.
    TableSrv,
    TableUav,
    TableCbv,
    TableOther,
    /// The views of the view heap that shaders pick by index
    /// (`draw.rs` `heap_buffers`), per copy the span of its views.
    HeapViews,
    /// Indirect arguments (records and counts).
    Indirect,
    /// The source of a title copy.
    CopySource,
    /// The destination of a title copy (or of a read back).
    CopyDest,
    /// A fill of the list's upload memory or a copy taken to the card.
    Fill,
    /// A range of a call of the ray-tracing structure builder.
    RtRange,
    /// A whole copy of title memory a program reaches by address (`crate::memory`).
    RtWhole,
}

#[cfg(feature = "diagnostics")]
const WHOS: usize = 17;
#[cfg(feature = "diagnostics")]
const WHO_WORDS: [&str; WHOS] = [
    "root SRV with an engine size",
    "root SRV without a size",
    "root CBV",
    "root UAV",
    "vertex buffer",
    "index buffer",
    "table SRV",
    "table UAV",
    "table CBV",
    "table view of another kind",
    "view heap picked by index (declared: the span of the copy's views)",
    "indirect arguments",
    "title copy source",
    "title copy destination",
    "fill or copy on the card",
    "ray-tracing builder range",
    "ray-tracing whole copy",
];

/// What a refresh was scheduled for: who, and the bytes from its address
/// the title's call declares (`None`: no size is known). Zero-sized
/// outside diagnostics builds.
#[derive(Clone, Copy)]
pub(crate) struct Ask {
    #[cfg(feature = "diagnostics")]
    who: Who,
    /// `u64::MAX`: unknown.
    #[cfg(feature = "diagnostics")]
    #[allow(dead_code)]
    declared: u64,
}

impl Ask {
    #[cfg(feature = "diagnostics")]
    #[inline]
    pub(crate) fn new(who: Who, declared: Option<u64>) -> Ask {
        Ask { who, declared: declared.unwrap_or(u64::MAX) }
    }

    #[cfg(not(feature = "diagnostics"))]
    #[inline]
    pub(crate) fn new(who: Who, declared: Option<u64>) -> Ask {
        let _ = (who, declared);
        Ask {}
    }

    /// Declaring `bytes`.
    #[inline]
    pub(crate) fn sized(who: Who, bytes: u64) -> Ask {
        Ask::new(who, Some(bytes))
    }

    /// With no size known.
    #[inline]
    pub(crate) fn sizeless(who: Who) -> Ask {
        Ask::new(who, None)
    }

    /// Who asked, in words.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn who_words(&self) -> &'static str {
        WHO_WORDS[self.who as usize]
    }

    /// Who asked.
    #[cfg(feature = "diagnostics")]
    #[allow(dead_code)]
    pub(crate) fn who(&self) -> Who {
        self.who
    }

    /// The bytes the title's call declares, if it declares any.
    #[cfg(feature = "diagnostics")]
    #[allow(dead_code)]
    pub(crate) fn declared(&self) -> Option<u64> {
        (self.declared != u64::MAX).then_some(self.declared)
    }
}

impl Ask {
    /// An ask of a test, which asks as a fill does and declares nothing.
    #[cfg(test)]
    pub(crate) fn test() -> Ask {
        Ask::sizeless(Who::Fill)
    }
}
