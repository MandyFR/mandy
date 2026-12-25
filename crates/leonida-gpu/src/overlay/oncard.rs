//! A panel's pixels in the card's own memory.
//!
//! A panel is painted by the processor into an upload buffer, which is the PC's
//! memory: read from there, it crosses the bus again with every picture shown,
//! made ones too, though nothing on it changed. A panel that stays is copied
//! once into a buffer on the card and read from that.
//!
//! - Its second present with the same pixels records the copy: one that changes
//!   with every frame is read where it is, as it was.
//! - Presents go out by two queues (the graphics one, and the presents' own with
//!   frame generation), and no order holds between them. So the card's copy is
//!   read only once the list that made it has run by the word of the fence that
//!   lets go what the list used ([`Landing`]); until then the upload buffer is.
//! - Then the upload buffer is let go, and the card's with the panel. A buffer no
//!   list reads any more is filled again for the next pixels.
//!
//! The same program reads either (a buffer, at the same places), so that the
//! picture is the same to the last bit.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// Under this a panel is read from the upload buffer: the frame-rate line is.
pub(super) const LEAST: u64 = 256 << 10;

/// A buffer on the card, held by every list that reads or writes it.
pub(super) struct Buffer {
    resource: ID3D12Resource,
    bytes: u64,
}

/// Where a panel's pixels are.
#[derive(Default)]
pub(super) enum OnCard {
    #[default]
    Not,
    /// No room for them there: not asked again for this panel.
    Refused,
    /// On a list that may not have run, with what says that it has.
    Sent(Arc<Buffer>, Arc<AtomicBool>),
    There(Arc<Buffer>),
}

/// Says that the list it was made for has run, as it goes: what keeps it lets it go
/// then. One whose list was never run (`never`) goes without a word.
struct Landing {
    landed: Arc<AtomicBool>,
    never: bool,
}

impl Drop for Landing {
    fn drop(&mut self) {
        if !self.never {
            self.landed.store(true, Ordering::Release);
        }
    }
}

/// What a list that draws panels reads: kept until it has run.
#[derive(Default)]
pub(crate) struct Keep {
    pub(super) buffers: Vec<ID3D12Resource>,
    pub(super) card: Vec<Arc<Buffer>>,
    landing: Vec<Landing>,
}

impl Keep {
    pub(super) fn is_empty(&self) -> bool {
        self.buffers.is_empty() && self.card.is_empty()
    }

    pub(super) fn add(&mut self, other: Keep) {
        self.buffers.extend(other.buffers);
        self.card.extend(other.card);
        self.landing.extend(other.landing);
    }

    /// The list was never run: nothing it was to copy is there.
    pub(crate) fn never_ran(&mut self) {
        for landing in &mut self.landing {
            landing.never = true;
        }
    }
}

impl OnCard {
    /// Takes note of a copy that has run; one whose list never did is to be made again.
    pub(super) fn settle(&mut self) {
        if let OnCard::Sent(buffer, landed) = self {
            let alone = Arc::strong_count(landed) == 1;
            if landed.load(Ordering::Acquire) {
                *self = OnCard::There(Arc::clone(buffer));
            } else if alone {
                *self = OnCard::Not;
            }
        }
    }

    pub(super) fn there(&self) -> Option<&Arc<Buffer>> {
        match self {
            OnCard::There(buffer) => Some(buffer),
            _ => None,
        }
    }

    /// The buffer, for other pixels: these are no longer shown.
    pub(super) fn leave(&mut self) -> Option<Arc<Buffer>> {
        match std::mem::take(self) {
            OnCard::Sent(buffer, _) | OnCard::There(buffer) => Some(buffer),
            _ => None,
        }
    }

    /// Records into `list` the copy of `bytes` of `upload` to the card, into `spare` where no list uses that any more and
    /// it has the size, else a new buffer. The list has to be kept by `keep` until it has run.
    pub(super) fn send(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        upload: &ID3D12Resource,
        bytes: u64,
        spare: &mut Option<Arc<Buffer>>,
        keep: &mut Keep,
    ) {
        let fits = |b: &Buffer| b.bytes >= bytes && b.bytes / 2 <= bytes;
        let again = spare.take_if(|b| Arc::get_mut(b).is_some_and(|b| fits(b)));
        let Some(buffer) = again.or_else(|| Buffer::new(device, bytes).map(Arc::new)) else {
            *self = OnCard::Refused;
            return;
        };
        // SAFETY: an open list; both buffers hold `bytes` and are kept until it has run. The card's is in the common
        // state, as every buffer is between two lists, and becomes a copy's destination by itself.
        unsafe { list.CopyBufferRegion(&buffer.resource, 0, upload, 0, bytes) };
        let landed = Arc::new(AtomicBool::new(false));
        keep.buffers.push(upload.clone());
        keep.card.push(Arc::clone(&buffer));
        keep.landing.push(Landing { landed: Arc::clone(&landed), never: false });
        *self = OnCard::Sent(buffer, landed);
    }
}

impl Buffer {
    fn new(device: &ID3D12Device, bytes: u64) -> Option<Buffer> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer into our own out value.
        unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
        }
        .inspect_err(|e| tracing::warn!(error = %e, bytes, "overlay: no buffer on the card, the panel is read from the PC's memory"))
        .ok()?;
        let resource = made?;
        crate::hostmem::committed(crate::hostmem::Pool::Upload, &heap, &resource);
        Some(Buffer { resource, bytes })
    }

    pub(super) fn resource(&self) -> &ID3D12Resource {
        &self.resource
    }
}

#[cfg(test)]
mod tests {
    use super::super::hardware::Bench;
    use super::*;

    fn sent() -> (OnCard, Keep, Bench) {
        let bench = Bench::software().expect("the software adapter");
        let upload = bench.buffer(LEAST, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let (mut at, mut keep) = (OnCard::default(), Keep::default());
        at.send(&bench.device, &bench.list, &upload, LEAST, &mut None, &mut keep);
        (at, keep, bench)
    }

    #[test]
    fn the_copy_is_read_once_what_its_list_used_is_let_go() {
        let (mut at, keep, _bench) = sent();
        at.settle();
        assert!(at.there().is_none() && matches!(at, OnCard::Sent(..)));
        drop(keep);
        at.settle();
        assert!(at.there().is_some());
    }

    #[test]
    fn a_copy_whose_list_never_ran_is_made_again() {
        let (mut at, mut keep, _bench) = sent();
        keep.never_ran();
        at.settle();
        assert!(matches!(at, OnCard::Sent(..)), "not known yet");
        drop(keep);
        at.settle();
        assert!(matches!(at, OnCard::Not));
    }

    #[test]
    fn a_buffer_is_filled_again_only_when_no_list_has_it() {
        let (mut at, keep, bench) = sent();
        let first = std::ptr::from_ref(at.leave().as_ref().expect("a buffer").as_ref());
        assert!(matches!(at, OnCard::Not));
        let mut spare = keep.card.first().cloned();
        let upload = bench.buffer(LEAST, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let again = |at: &mut OnCard, spare: &mut Option<Arc<Buffer>>, bytes| {
            let mut keep = Keep::default();
            at.send(&bench.device, &bench.list, &upload, bytes, spare, &mut keep);
            std::ptr::from_ref(keep.card[0].as_ref())
        };
        assert_ne!(again(&mut at, &mut spare, LEAST), first, "a list may still read it");
        assert!(spare.is_some());
        drop(keep);
        at = OnCard::Not;
        assert_ne!(again(&mut at, &mut spare, LEAST / 4), first, "far too large for these");
        at = OnCard::Not;
        assert_eq!(again(&mut at, &mut spare, LEAST), first);
        assert!(spare.is_none());
    }
}
