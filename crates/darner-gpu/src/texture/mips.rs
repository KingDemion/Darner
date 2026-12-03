use darner_formats::texture::{Dimension, Layout};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const ALL: u32 = u32::MAX;

/// The first upload and the pending levels are claimed together. Multiple refreshes
/// before submission contribute to the same mask.
pub(super) struct Uploads(AtomicU64);

impl Uploads {
    const FIRST: u64 = 1 << 32;

    pub(super) fn new() -> Self {
        Self(AtomicU64::new(Self::FIRST | u64::from(ALL)))
    }

    pub(super) fn uploaded(&self) -> bool {
        self.0.load(Ordering::Acquire) & Self::FIRST == 0
    }

    pub(super) fn dirty(&self) -> bool {
        self.0.load(Ordering::Acquire) as u32 != 0
    }

    pub(super) fn changed(&self, levels: u32) {
        self.0.fetch_or(u64::from(levels), Ordering::Release);
    }

    pub(super) fn claim(&self) -> Option<(bool, u32)> {
        let state = self.0.swap(0, Ordering::AcqRel);
        (state != 0).then_some((state & Self::FIRST != 0, state as u32))
    }

    pub(super) fn copied(&self) {
        self.0.store(0, Ordering::Release);
    }

    /// A movie plane uses a separate buffer. Its copy does not consume staged writes.
    pub(super) fn copied_plane(&self) {
        self.0.fetch_and(u64::from(ALL), Ordering::Release);
    }
}

pub(super) fn supported(layout: &Layout) -> bool {
    layout.desc.dimension == Dimension::Tex2d
        && layout.slices == 1
        && layout.desc.samples == 1
        && layout.desc.block == 4
        && (2..=32).contains(&layout.mips.len())
        && layout.first_tail_mip != 0
}

pub(super) fn includes(levels: u32, mip: u32) -> bool {
    levels == ALL || (mip < 32 && levels & (1 << mip) != 0)
}

/// The non-tail levels of a single slice run from smallest to largest in memory.
fn range(layout: &Layout, mip: usize) -> Range<usize> {
    let end = if mip == 0 {
        layout.slice_size
    } else {
        layout.mips[mip - 1].offset
    };
    layout.mips[mip].offset as usize..end as usize
}

/// The watch reports sorted, absolute 64 KiB page numbers. One page may cross
/// level boundaries or touch the packed tail, even when only a few bytes changed.
pub(super) fn changed(layout: &Layout, base: usize, pages: &[(usize, u64)]) -> u32 {
    let touches = |span: Range<usize>| {
        let first = (base + span.start) / crate::watch::PAGE;
        let last = (base + span.end).div_ceil(crate::watch::PAGE);
        let i = pages.partition_point(|&(page, _)| page < first);
        pages.get(i).is_some_and(|&(page, _)| page < last)
    };
    let tail = layout.first_tail_mip as usize;
    if tail < layout.mips.len() && touches(0..layout.alignment as usize) {
        return ALL;
    }
    let mut levels = 0;
    for mip in 0..tail {
        if touches(range(layout, mip)) {
            levels |= 1 << mip;
        }
    }
    levels
}

/// A detile reads whole mip spans, including blocks on pages that were clean.
/// A refused source read invalidates this selection and the caller retries the full texture.
pub(super) fn read(
    layout: &Layout,
    levels: u32,
    buffer: &mut [u8],
    mut copy: impl FnMut(usize, &mut [u8]) -> bool,
) -> Option<usize> {
    if levels == ALL {
        return copy(0, buffer).then_some(buffer.len());
    }
    let mut bytes = 0;
    for mip in 0..layout.first_tail_mip as usize {
        if includes(levels, mip as u32) {
            let span = range(layout, mip);
            bytes += span.len();
            if !copy(span.start, buffer.get_mut(span)?) {
                return None;
            }
        }
    }
    Some(bytes)
}
