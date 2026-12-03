use super::*;
use crate::memcalls::sys::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
};

#[test]
fn one_watched_bc7_mip_matches_a_full_refresh() {
    let _watch = crate::watch::one_view_test();
    let Some(host) = host() else { return };
    let desc = [3, 0, 0, 0, 2048, 0, 2048, 0xc_0001, 98, 1, 0, 0x10a, 0, 0];
    let size = crate::resource::placed_bytes(&desc).unwrap() as usize;
    const MEM_WRITE_WATCH: u32 = 0x20_0000;
    // SAFETY: this test owns the committed allocation through the last readback.
    let ptr = unsafe {
        VirtualAlloc(
            std::ptr::null(),
            size,
            MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH,
            PAGE_READWRITE,
        )
    }
    .cast::<u8>();
    assert!(!ptr.is_null());
    // SAFETY: the allocation holds exactly these bytes and the refresh only reads them.
    let tiled = unsafe { std::slice::from_raw_parts_mut(ptr, size) };
    for (i, b) in tiled.iter_mut().enumerate() {
        *b = (i ^ (i >> 7) ^ (i >> 13)) as u8;
    }
    let resource = crate::resource::texture_at(ptr as u64, &desc).unwrap();
    crate::resource::want_level(resource, 0);
    let copy = crate::resource::host_copy(resource).unwrap();
    let staging = staging(resource, &copy, 0).unwrap();
    let mut upload = PreludeUpload {
        staging: staging.clone(),
        copy: copy.clone(),
        on_demand: None,
        resource: resource as usize,
        hoisted: None,
        levels: mips::ALL,
    };
    let run_upload = |upload: &PreludeUpload| {
        let list = host.new_list().unwrap();
        crate::list::ensure_state(&list, resource, D3D12_RESOURCE_STATE_COPY_DEST.0 as u32);
        upload.record(&list.list);
        list.close();
        host.execute(&[&list]);
    };
    assert_eq!(staging.refresh_now(), staging.read);
    assert_eq!(upload.finish_refresh(), Some(true));
    assert_eq!(upload.levels, mips::ALL);
    run_upload(&upload);

    // Poison one clean mip in staging after its first upload. A full detile would
    // erase the marker, and a full GPU copy would put it in the readback.
    let clean_byte = staging
        .data
        .wrapping_add(staging.footprints[0].Offset as usize);
    // SAFETY: the initial upload has completed and the test owns this staging buffer.
    let marker = unsafe {
        let marker = clean_byte.read() ^ 0xff;
        clean_byte.write(marker);
        marker
    };
    let replacement = vec![0x79; 256 * 256];
    staging
        .layout
        .tile(tiled, 3, 0, &replacement, 64 * 16, replacement.len())
        .unwrap();
    assert_eq!(
        staging.refresh_now(),
        replacement.len(),
        "only the 256x256 BC7 level is read"
    );
    assert_eq!(upload.finish_refresh(), Some(false));
    assert_eq!(upload.levels, 1 << 3);
    // SAFETY: the synchronous refresh is complete and the staging mapping is live.
    assert_eq!(unsafe { clean_byte.read() }, marker);
    run_upload(&upload);
    assert_eq!(staging.refresh_now(), 0);
    assert_eq!(upload.finish_refresh(), None);

    let back = host.read_back_buffer(staging.bytes).unwrap();
    let list = host.new_list().unwrap();
    crate::list::ensure_state(&list, resource, D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32);
    for (i, footprint) in staging.footprints.iter().enumerate() {
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the readback buffer outlives the command.
            pResource: unsafe { std::mem::transmute_copy(&back) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: *footprint,
            },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the host texture outlives the command.
            pResource: unsafe { std::mem::transmute_copy(&copy.texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: i as u32,
            },
        };
        // SAFETY: these are the device's copyable footprints for this texture.
        unsafe { list.list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
    }
    list.close();
    host.execute(&[&list]);
    let mut data = std::ptr::null_mut();
    // SAFETY: the readback resource covers all footprints and the commands have completed.
    unsafe { back.Map(0, None, Some(&mut data)).unwrap() };
    // SAFETY: Map returned the start of the live readback buffer.
    let readback = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), staging.bytes as usize) };
    for (i, m) in staging.layout.mips.iter().enumerate() {
        let fp = staging.footprints[i];
        let pitch = fp.Footprint.RowPitch as usize;
        let width = m.width as usize * 16;
        let mut expected = vec![0; width * m.height as usize];
        let len = expected.len();
        staging
            .layout
            .detile(tiled, i as u32, 0, &mut expected, width, len)
            .unwrap();
        for (row, expected) in expected.chunks_exact(width).enumerate() {
            let offset = fp.Offset as usize + row * pitch;
            assert!(
                readback[offset..offset + width] == *expected,
                "mip {i}, row {row}"
            );
        }
    }
    // SAFETY: the CPU read is complete.
    unsafe { back.Unmap(0, None) };

    let tail = staging.layout.first_tail_mip;
    let offset = staging.layout.offset(tail, 0, 0, 0).unwrap() as usize;
    tiled[offset] ^= 1;
    assert_eq!(
        staging.refresh_now(),
        staging.read,
        "a packed-tail write refreshes the chain"
    );
    assert_eq!(upload.finish_refresh(), Some(false));
    assert_eq!(upload.levels, mips::ALL);
    run_upload(&upload);
    {
        let _mapping = crate::watch::title_memory_remapping_of(&[(ptr as usize, size)]);
        crate::watch::title_memory_remapped(ptr as usize, size);
    }
    assert_eq!(
        staging.refresh_now(),
        staging.read,
        "the old reservation cannot describe a remap"
    );
    assert_eq!(upload.finish_refresh(), Some(false));
    assert_eq!(upload.levels, mips::ALL);
    unstage(resource);
    let other = super::staging(resource, &copy, 0).unwrap();
    assert!(!Arc::ptr_eq(&staging, &other));
    let offset = staging.layout.offset(3, 0, 0, 0).unwrap() as usize;
    tiled[offset] ^= 1;
    assert_eq!(staging.refresh_now(), replacement.len());
    assert_eq!(upload.finish_refresh(), Some(false));
    assert_eq!(
        upload.levels,
        mips::ALL,
        "two staging buffers can overwrite each other's mips on the GPU"
    );
    crate::resource::resource_release(resource);
    crate::watch::title_memory_freed(ptr as usize, size);
    // SAFETY: no live command or test code reads the title allocation again.
    unsafe { VirtualFree(ptr.cast(), 0, MEM_RELEASE) };
}

#[test]
fn a_watch_page_crossing_two_mips_selects_both() {
    use crate::watch::PAGE;
    use darner_formats::texture::{Dimension, Swizzle, Texture, TextureDesc};

    let desc = TextureDesc {
        dimension: Dimension::Tex2d,
        width: 2048,
        height: 2048,
        depth_or_array: 1,
        mips: 12,
        format: 98,
        samples: 1,
        swizzle: Swizzle::SW_64KB_D,
    };
    let texture = Texture::new(&desc).unwrap();
    let layout = &texture.planes[0].layout;
    let base = PAGE + 4096;
    let boundary = (base + layout.mips[2].offset as usize) / PAGE;
    assert_eq!(
        mips::changed(layout, base, &[(boundary, 1)]),
        (1 << 2) | (1 << 3)
    );
    assert_eq!(mips::changed(layout, base, &[(base / PAGE, 2)]), mips::ALL);
    let array = Texture::new(&TextureDesc {
        depth_or_array: 2,
        ..desc
    })
    .unwrap();
    assert!(!mips::supported(&array.planes[0].layout));
}
