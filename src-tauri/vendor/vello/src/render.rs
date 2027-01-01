// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Take an encoded scene and create a graph to render it

use std::sync::atomic::{AtomicU32, Ordering};
use crate::recording::{BufferProxy, ImageFormat, ImageProxy, Recording, ResourceProxy};
use crate::shaders::FullShaders;
use crate::{AaConfig, RenderParams};

#[cfg(feature = "wgpu")]

use vello_encoding::{Encoding, Resolver, WorkgroupSize, make_mask_lut, make_mask_lut_4, make_mask_lut_16};

#[derive(Clone, Copy, Debug)]
enum AtlasProxyAction {
    Created,
    Reused,
    Resized,
}

/// State for a render in progress.
/// Ligma: the scene buffer last uploaded, to pack the next into
pub(crate) static SPARE: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

/// Ligma: the texture gradients' ramps are written into, kept from one
/// render to the next, as making one takes most of a millisecond
static GRADIENTS: std::sync::Mutex<Option<ImageProxy>> = std::sync::Mutex::new(None);

/// Ligma: a scene kept on the GPU after it's drawn, to draw again
pub struct Retained {
    pub id: u64,
    layout: vello_encoding::Layout,
    scene: BufferProxy,
    gradient: ResourceProxy,
}

pub struct Render {
    /// Ligma: the scene and its gradients are kept, not freed
    kept: bool,
    /// Ligma: gradients in `GRADIENTS`, not freed
    shared_gradients: bool,
    fine_wg_count: Option<WorkgroupSize>,
    fine_resources: Option<FineResources>,
    mask_buf: Option<ResourceProxy>,
    /// Ligma: the bump buffer's read back after fine rather than before it,
    /// so the render's dispatches share one compute pass, see `record_fine`
    pub(crate) late_download: bool,
    late_bump: Option<BufferProxy>,

    #[cfg(feature = "debug_layers")]
    captured_buffers: Option<CapturedBuffers>,
}

#[cfg(feature = "debug_layers")]
impl Drop for Render {
    fn drop(&mut self) {
        if self.captured_buffers.is_some() {
            unreachable!("Render captured buffers without freeing them");
        }
    }
}

/// Ligma: scenes with as many draw objects have tiles put down past
/// `PAUSE_AFTER` commands, so frames to show get a turn between dispatches, see
/// `PAUSE_NEVER` in fine.wgsl. Set by tests
pub static PAUSE_DRAWS: AtomicU32 = AtomicU32::new(200);
pub static PAUSE_AFTER: AtomicU32 = AtomicU32::new(400);
/// Draw objects a round's added for, which all may be in one tile
const PAUSE_EACH: u32 = 100;
/// `PAUSED_MOST` in fine.wgsl
const PAUSED_MOST: u32 = 64;
/// How many there are, and where each is
const PAUSED_TILES: u64 = 16 + PAUSED_MOST as u64 * 16;
/// `PAUSED_SIZE` in fine.wgsl
const PAUSED_SIZE: u64 = 2432 * 16;

/// Ligma: `ConfigUniform::pause` for a scene
fn pause(config: &vello_encoding::RenderConfig) -> u32 {
    if config.gpu.layout.n_draw_objects < PAUSE_DRAWS.load(Ordering::Relaxed) { 0 } else { 1 | PAUSE_AFTER.load(Ordering::Relaxed) << 2 }
}

/// Ligma: how many of binning's partitions, of 256 draw objects each, coarse
/// goes over at once, which takes a GPU up to a millisecond. Set by tests
pub static COARSE_EACH: AtomicU32 = AtomicU32::new(8);
/// The most rounds, each going over more past them
const COARSE_MOST: u32 = 64;
/// Counted for tests: rounds, and draw objects gone over in the biggest since
/// it was last taken
pub static COARSE_ROUNDS: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// `KEPT_SIZE` in coarse.wgsl
const COARSE_KEPT: u64 = 40 * 4;

/// Ligma: `ConfigUniform::coarse` for a scene of `draws`, and how many rounds
/// that takes
fn coarse_rounds(draws: u32) -> (u32, u32) {
    let partitions = draws.div_ceil(256);
    let each = COARSE_EACH.load(Ordering::Relaxed).max(partitions.div_ceil(COARSE_MOST)).max(1);
    let rounds = partitions.div_ceil(each).max(1);
    COARSE_ROUNDS[0].fetch_add(rounds, Ordering::Relaxed);
    COARSE_ROUNDS[1].fetch_max(draws.min(each.saturating_mul(256)), Ordering::Relaxed);
    if rounds > 1 { (each, rounds) } else { (0, 1) }
}

/// Ligma: `ConfigUniform::premultiplied`
fn premultiplied(params: &RenderParams) -> u32 {
    params.premultiplied as u32 | u32::from(params.antialiasing_method == AaConfig::Msaa16) << 1
}

/// Resources produced by pipeline, needed for fine rasterization.
struct FineResources {
    aa_config: AaConfig,
    config: vello_encoding::ConfigUniform,

    config_buf: ResourceProxy,
    bump_buf: ResourceProxy,
    tile_buf: ResourceProxy,
    segments_buf: ResourceProxy,
    ptcl_buf: ResourceProxy,
    gradient_image: ResourceProxy,
    info_bin_data_buf: ResourceProxy,
    image_atlas: ResourceProxy,
    blend_spill_buf: ResourceProxy,

    out_image: ImageProxy,
}

/// A collection of internal buffers that are used for debug visualization when the
/// `debug_layers` feature is enabled. The contents of these buffers remain GPU resident
/// and must be freed directly by the caller.
///
/// Some of these buffers are also scheduled for a download to allow their contents to be
/// processed for CPU-side validation. These buffers are documented as such.
#[cfg(feature = "debug_layers")]
pub struct CapturedBuffers {
    pub sizes: vello_encoding::BufferSizes,

    /// Buffers that remain GPU-only
    pub path_bboxes: BufferProxy,

    /// Buffers scheduled for download
    pub lines: BufferProxy,
}

#[cfg(feature = "debug_layers")]
impl CapturedBuffers {
    pub fn release_buffers(self, recording: &mut Recording) {
        recording.free_buffer(self.path_bboxes);
        recording.free_buffer(self.lines);
    }
}

impl Default for Render {
    fn default() -> Self {
        Self::new()
    }
}

impl Render {
    pub fn new() -> Self {
        Self {
            kept: false,
            shared_gradients: false,
            fine_wg_count: None,
            fine_resources: None,
            mask_buf: None,
            late_download: false,
            late_bump: None,
            #[cfg(feature = "debug_layers")]
            captured_buffers: None,
        }
    }

    /// Prepare a recording for the coarse rasterization phase.
    ///
    /// The `robust` parameter controls whether we're preparing for readback
    /// of the atomic bump buffer, for robust dynamic memory.
    pub fn render_encoding_coarse(
        &mut self,
        encoding: &Encoding,
        resolver: &mut Resolver,
        shaders: &FullShaders,
        persistent_image_atlas: &mut Option<ImageProxy>,
        retained: &mut Option<Retained>,
        params: &RenderParams,
        robust: bool,
    ) -> Recording {
        use vello_encoding::RenderConfig;
        let mut recording = Recording::default();
        // Ligma: the kept scene drawn again, as it's packed and uploaded
        // already, with the images it draws in the atlas as they were
        if params.reuse
            && let (Some(kept), Some(image_atlas)) = (retained.as_ref(), *persistent_image_atlas)
            && kept.id == params.retain
        {
            self.kept = true;
            let (layout, scene, gradient) = (kept.layout, kept.scene, kept.gradient);
            let mut cpu_config = RenderConfig::new(&layout, params.width, params.height, &params.base_color);
            cpu_config.gpu.view = params.view;
            cpu_config.gpu.premultiplied = premultiplied(params);
            cpu_config.gpu.parts = params.parts.map(u32::from_le_bytes);
            cpu_config.gpu.pause = pause(&cpu_config);
            self.record_coarse(&mut recording, shaders, &cpu_config, ResourceProxy::Buffer(scene), gradient, image_atlas, params, robust);
            return recording;
        }
        // Any other scene drawn takes the atlas, so what's kept goes
        if let Some(kept) = retained.take() {
            recording.free_resource(ResourceProxy::Buffer(kept.scene));
            recording.free_resource(kept.gradient);
        }
        // Ligma: the last frame's, so its memory's used again
        let mut packed = std::mem::take(&mut *SPARE.lock().unwrap());
        packed.clear();

        let (layout, ramps, images) = resolver.resolve(encoding, &mut packed);
        let gradient_image = if params.retain == 0 {
            // Ligma: written into the kept texture, made taller as needed
            self.shared_gradients = true;
            let mut kept = GRADIENTS.lock().unwrap();
            let (width, height) = (ramps.width.max(1), ramps.height.max(1));
            let proxy = match *kept {
                // Any, where there are none to draw
                Some(proxy) if ramps.height == 0 || (proxy.width == width && proxy.height >= height) => proxy,
                old => {
                    if let Some(old) = old {
                        recording.free_image(old);
                    }
                    let proxy = ImageProxy::new(width, height.next_power_of_two().max(16), ImageFormat::Rgba16Uint);
                    *kept = Some(proxy);
                    proxy
                }
            };
            if ramps.height > 0 {
                recording.write_rows(proxy, ramps.shared.clone(), ramps.stamps.clone());
            }
            ResourceProxy::Image(proxy)
        } else if ramps.height == 0 {
            ResourceProxy::new_image(1, 1, ImageFormat::Rgba16Uint)
        } else {
            let data: &[u8] = bytemuck::cast_slice(ramps.data);
            ResourceProxy::Image(recording.upload_image(
                ramps.width,
                ramps.height,
                ImageFormat::Rgba16Uint,
                data,
            ))
        };
        let atlas_width = images.width.max(1);
        let atlas_height = images.height.max(1);
        let (image_atlas, atlas_proxy_action) = match persistent_image_atlas {
            // Ligma: a scene drawing no images leaves the atlas as it is, as
            // it was made again, tens of megabytes, and every image copied
            // into it again, each time renders with and without them took
            // turns, as blurs' and the view's do
            Some(proxy) if images.width == 0 || (proxy.width == atlas_width && proxy.height == atlas_height) => {
                (*proxy, AtlasProxyAction::Reused)
            }
            Some(proxy) => {
                recording.free_image(*proxy);
                let new_proxy = ImageProxy::new(atlas_width, atlas_height, ImageFormat::Rgba8);
                *persistent_image_atlas = Some(new_proxy);
                (new_proxy, AtlasProxyAction::Resized)
            }
            None => {
                let proxy = ImageProxy::new(atlas_width, atlas_height, ImageFormat::Rgba8);
                *persistent_image_atlas = Some(proxy);
                (proxy, AtlasProxyAction::Created)
            }
        };
        if !matches!(atlas_proxy_action, AtlasProxyAction::Reused)
            || !images.images.is_empty()
        {
            log::debug!(
                "image atlas {}x{}: {:?}, {} upload(s)",
                atlas_width,
                atlas_height,
                atlas_proxy_action,
                images.images.len()
            );
        }
        for image in images.images {
            recording.write_image(image_atlas, image.1, image.2, image.0.clone());
        }
        let mut cpu_config =
            RenderConfig::new(&layout, params.width, params.height, &params.base_color);
        cpu_config.gpu.view = params.view;
        cpu_config.gpu.premultiplied = premultiplied(params);
        cpu_config.gpu.parts = params.parts.map(u32::from_le_bytes);
        cpu_config.gpu.pause = pause(&cpu_config);
        // HACK: The coarse workgroup counts is the number of active bins.
        // Ligma: binning covers any number of bins, in blocks
        if false {
            log::warn!(
                "Trying to paint too large image. {}x{}.\n\
                See https://github.com/linebender/vello/issues/680 for details",
                params.width,
                params.height
            );
        }
        if packed.is_empty() {
            // HACK: wgpu doesn't allow empty buffers, so we make sure that the scene buffer we upload
            // can contain at least one array item.
            // The values passed here should never be read, because the scene size in config
            // is zero.
            packed.resize(size_of::<u32>(), u8::MAX);
        }
        let scene_proxy = recording.upload("vello.scene", packed);
        let scene_buf = ResourceProxy::Buffer(scene_proxy);
        if params.retain != 0 {
            self.kept = true;
            *retained = Some(Retained { id: params.retain, layout, scene: scene_proxy, gradient: gradient_image });
        }
        self.record_coarse(&mut recording, shaders, &cpu_config, scene_buf, gradient_image, image_atlas, params, robust);
        recording
    }

    /// Ligma: what `render_encoding_coarse` records once the scene's on the
    /// GPU
    #[allow(clippy::too_many_arguments)]
    fn record_coarse(
        &mut self,
        recording: &mut Recording,
        shaders: &FullShaders,
        cpu_config: &vello_encoding::RenderConfig,
        scene_buf: ResourceProxy,
        gradient_image: ResourceProxy,
        image_atlas: ImageProxy,
        params: &RenderParams,
        robust: bool,
    ) {
        let buffer_sizes = &cpu_config.buffer_sizes;
        let wg_counts = &cpu_config.workgroup_counts;
        // Ligma: cleared before the first dispatch, as no stage before
        // flatten takes it, so the clear doesn't end a compute pass midway
        let bump_buf = BufferProxy::new(
            buffer_sizes.bump_alloc.size_in_bytes().into(),
            "vello.bump_buf",
        );
        recording.clear_all(bump_buf);
        let (each, rounds) = coarse_rounds(cpu_config.gpu.layout.n_draw_objects);
        let gpu = vello_encoding::ConfigUniform { coarse: each, ..cpu_config.gpu };
        let bins = wg_counts.coarse.0 as u64 * wg_counts.coarse.1 as u64 * 4;
        let coarse_kept = if rounds > 1 {
            let kept = BufferProxy::new(bins + gpu.width_in_tiles as u64 * gpu.height_in_tiles as u64 * COARSE_KEPT, "vello.coarse_kept");
            recording.clear_first(kept, bins);
            kept
        } else {
            BufferProxy::new(16, "vello.coarse_none")
        };
        let config_buf = ResourceProxy::Buffer(
            recording.upload_uniform("vello.config", bytemuck::bytes_of(&gpu)),
        );
        let info_bin_data_buf = ResourceProxy::new_buf(
            buffer_sizes.bin_data.size_in_bytes() as u64,
            "vello.info_bin_data_buf",
        );
        let tile_buf =
            ResourceProxy::new_buf(buffer_sizes.tiles.size_in_bytes().into(), "vello.tile_buf");
        let segments_buf = ResourceProxy::new_buf(
            buffer_sizes.segments.size_in_bytes().into(),
            "vello.segments_buf",
        );
        let ptcl_buf =
            ResourceProxy::new_buf(buffer_sizes.ptcl.size_in_bytes().into(), "vello.ptcl_buf");
        let reduced_buf = ResourceProxy::new_buf(
            buffer_sizes.path_reduced.size_in_bytes().into(),
            "vello.reduced_buf",
        );
        // TODO: really only need pathtag_wgs - 1
        recording.dispatch(
            shaders.pathtag_reduce,
            wg_counts.path_reduce,
            [config_buf, scene_buf, reduced_buf],
        );
        let mut pathtag_parent = reduced_buf;
        let mut large_pathtag_bufs = None;
        let use_large_path_scan = wg_counts.use_large_path_scan && !shaders.pathtag_is_cpu;
        if use_large_path_scan {
            let reduced2_buf = ResourceProxy::new_buf(
                buffer_sizes.path_reduced2.size_in_bytes().into(),
                "vello.reduced2_buf",
            );
            recording.dispatch(
                shaders.pathtag_reduce2,
                wg_counts.path_reduce2,
                [reduced_buf, reduced2_buf],
            );
            let reduced_scan_buf = ResourceProxy::new_buf(
                buffer_sizes.path_reduced_scan.size_in_bytes().into(),
                "reduced_scan_buf",
            );
            recording.dispatch(
                shaders.pathtag_scan1,
                wg_counts.path_scan1,
                [reduced_buf, reduced2_buf, reduced_scan_buf],
            );
            pathtag_parent = reduced_scan_buf;
            large_pathtag_bufs = Some((reduced2_buf, reduced_scan_buf));
        }

        let tagmonoid_buf = ResourceProxy::new_buf(
            buffer_sizes.path_monoids.size_in_bytes().into(),
            "vello.tagmonoid_buf",
        );
        let pathtag_scan = if use_large_path_scan {
            shaders.pathtag_scan_large
        } else {
            shaders.pathtag_scan
        };
        recording.dispatch(
            pathtag_scan,
            wg_counts.path_scan,
            [config_buf, scene_buf, pathtag_parent, tagmonoid_buf],
        );
        recording.free_resource(reduced_buf);
        if let Some((reduced2, reduced_scan)) = large_pathtag_bufs {
            recording.free_resource(reduced2);
            recording.free_resource(reduced_scan);
        }
        let path_bbox_buf = ResourceProxy::new_buf(
            buffer_sizes.path_bboxes.size_in_bytes().into(),
            "vello.path_bbox_buf",
        );
        recording.dispatch(
            shaders.bbox_clear,
            wg_counts.bbox_clear,
            [config_buf, path_bbox_buf],
        );
        let bump_buf = ResourceProxy::Buffer(bump_buf);
        let lines_buf =
            ResourceProxy::new_buf(buffer_sizes.lines.size_in_bytes().into(), "vello.lines_buf");
        recording.dispatch(
            shaders.flatten,
            wg_counts.flatten,
            [
                config_buf,
                scene_buf,
                tagmonoid_buf,
                path_bbox_buf,
                bump_buf,
                lines_buf,
            ],
        );
        let draw_reduced_buf = ResourceProxy::new_buf(
            buffer_sizes.draw_reduced.size_in_bytes().into(),
            "vello.draw_reduced_buf",
        );
        recording.dispatch(
            shaders.draw_reduce,
            wg_counts.draw_reduce,
            [config_buf, scene_buf, draw_reduced_buf],
        );
        let draw_monoid_buf = ResourceProxy::new_buf(
            buffer_sizes.draw_monoids.size_in_bytes().into(),
            "vello.draw_monoid_buf",
        );
        let clip_inp_buf = ResourceProxy::new_buf(
            buffer_sizes.clip_inps.size_in_bytes().into(),
            "vello.clip_inp_buf",
        );
        recording.dispatch(
            shaders.draw_leaf,
            wg_counts.draw_leaf,
            [
                config_buf,
                scene_buf,
                draw_reduced_buf,
                path_bbox_buf,
                draw_monoid_buf,
                info_bin_data_buf,
                clip_inp_buf,
            ],
        );
        recording.free_resource(draw_reduced_buf);
        let clip_el_buf = ResourceProxy::new_buf(
            buffer_sizes.clip_els.size_in_bytes().into(),
            "vello.clip_el_buf",
        );
        let clip_bic_buf = ResourceProxy::new_buf(
            buffer_sizes.clip_bics.size_in_bytes().into(),
            "vello.clip_bic_buf",
        );
        if wg_counts.clip_reduce.0 > 0 {
            recording.dispatch(
                shaders.clip_reduce,
                wg_counts.clip_reduce,
                [clip_inp_buf, path_bbox_buf, clip_bic_buf, clip_el_buf],
            );
        }
        let clip_bbox_buf = ResourceProxy::new_buf(
            buffer_sizes.clip_bboxes.size_in_bytes().into(),
            "vello.clip_bbox_buf",
        );
        if wg_counts.clip_leaf.0 > 0 {
            recording.dispatch(
                shaders.clip_leaf,
                wg_counts.clip_leaf,
                [
                    config_buf,
                    clip_inp_buf,
                    path_bbox_buf,
                    clip_bic_buf,
                    clip_el_buf,
                    draw_monoid_buf,
                    clip_bbox_buf,
                ],
            );
        }
        recording.free_resource(clip_inp_buf);
        recording.free_resource(clip_bic_buf);
        recording.free_resource(clip_el_buf);
        let draw_bbox_buf = ResourceProxy::new_buf(
            buffer_sizes.draw_bboxes.size_in_bytes().into(),
            "vello.draw_bbox_buf",
        );
        let bin_header_buf = ResourceProxy::new_buf(
            buffer_sizes.bin_headers.size_in_bytes().into(),
            "vello.bin_header_buf",
        );
        recording.dispatch(
            shaders.binning,
            wg_counts.binning,
            [
                config_buf,
                draw_monoid_buf,
                path_bbox_buf,
                clip_bbox_buf,
                draw_bbox_buf,
                bump_buf,
                info_bin_data_buf,
                bin_header_buf,
            ],
        );
        recording.free_resource(draw_monoid_buf);
        recording.free_resource(clip_bbox_buf);
        // Note: this only needs to be rounded up because of the workaround to store the tile_offset
        // in storage rather than workgroup memory.
        let path_buf =
            ResourceProxy::new_buf(buffer_sizes.paths.size_in_bytes().into(), "vello.path_buf");
        recording.dispatch(
            shaders.tile_alloc,
            wg_counts.tile_alloc,
            [
                config_buf,
                scene_buf,
                draw_bbox_buf,
                bump_buf,
                path_buf,
                tile_buf,
            ],
        );
        recording.free_resource(draw_bbox_buf);
        recording.free_resource(tagmonoid_buf);
        let indirect_count_buf = BufferProxy::new(
            buffer_sizes.indirect_count.size_in_bytes().into(),
            "vello.indirect_count",
        );
        recording.dispatch(
            shaders.path_count_setup,
            wg_counts.path_count_setup,
            [bump_buf, indirect_count_buf.into()],
        );
        let seg_counts_buf = ResourceProxy::new_buf(
            buffer_sizes.seg_counts.size_in_bytes().into(),
            "vello.seg_counts_buf",
        );
        recording.dispatch_indirect(
            shaders.path_count,
            indirect_count_buf,
            0,
            [
                config_buf,
                bump_buf,
                lines_buf,
                path_buf,
                tile_buf,
                seg_counts_buf,
            ],
        );
        recording.dispatch(
            shaders.backdrop,
            wg_counts.backdrop,
            [config_buf, bump_buf, path_buf, tile_buf],
        );
        for _ in 0..rounds {
            recording.dispatch(
                shaders.coarse,
                wg_counts.coarse,
                [
                    config_buf,
                    scene_buf,
                    draw_monoid_buf,
                    bin_header_buf,
                    info_bin_data_buf,
                    path_buf,
                    tile_buf,
                    bump_buf,
                    ptcl_buf,
                    coarse_kept.into(),
                ],
            );
        }
        recording.free_buffer(coarse_kept);
        recording.dispatch(
            shaders.path_tiling_setup,
            wg_counts.path_tiling_setup,
            [bump_buf, indirect_count_buf.into(), ptcl_buf],
        );
        recording.dispatch_indirect(
            shaders.path_tiling,
            indirect_count_buf,
            0,
            [
                bump_buf,
                seg_counts_buf,
                lines_buf,
                path_buf,
                tile_buf,
                segments_buf,
            ],
        );
        recording.free_buffer(indirect_count_buf);
        recording.free_resource(seg_counts_buf);
        if !self.kept {
            recording.free_resource(scene_buf);
        }
        recording.free_resource(draw_monoid_buf);
        recording.free_resource(bin_header_buf);
        recording.free_resource(path_buf);
        let out_image = ImageProxy::new(params.width, params.height, ImageFormat::Rgba8);
        let blend_spill_buf = BufferProxy::new(
            buffer_sizes.blend_spill.size_in_bytes().into(),
            "vello.blend_spill",
        );
        self.fine_wg_count = Some(wg_counts.fine);
        self.fine_resources = Some(FineResources {
            aa_config: params.antialiasing_method,
            config: cpu_config.gpu,
            config_buf,
            bump_buf,
            tile_buf,
            segments_buf,
            ptcl_buf,
            gradient_image,
            info_bin_data_buf,
            blend_spill_buf: ResourceProxy::Buffer(blend_spill_buf),
            image_atlas: ResourceProxy::Image(image_atlas),
            out_image,
        });
        if robust {
            if self.late_download {
                self.late_bump = bump_buf.as_buf().copied();
            } else {
                recording.download(*bump_buf.as_buf().unwrap());
            }
        }
        recording.free_resource(bump_buf);

        #[cfg(feature = "debug_layers")]
        {
            if robust {
                let path_bboxes = *path_bbox_buf.as_buf().unwrap();
                let lines = *lines_buf.as_buf().unwrap();
                recording.download(lines);

                self.captured_buffers = Some(CapturedBuffers {
                    sizes: cpu_config.buffer_sizes,
                    path_bboxes,
                    lines,
                });
            } else {
                recording.free_resource(path_bbox_buf);
                recording.free_resource(lines_buf);
            }
        }
        #[cfg(not(feature = "debug_layers"))]
        {
            recording.free_resource(path_bbox_buf);
            recording.free_resource(lines_buf);
        }

    }

    /// Run fine rasterization assuming the coarse phase succeeded.
    pub fn record_fine(&mut self, shaders: &FullShaders, recording: &mut Recording) {
        let fine_wg_count = self.fine_wg_count.take().unwrap();
        let fine = self.fine_resources.take().unwrap();
        match fine.aa_config {
            AaConfig::Area => {
                recording.dispatch(
                    shaders
                        .fine_area
                        .expect("shaders not configured to support AA mode: area"),
                    fine_wg_count,
                    [
                        fine.config_buf,
                        fine.segments_buf,
                        fine.ptcl_buf,
                        fine.info_bin_data_buf,
                        fine.blend_spill_buf,
                        ResourceProxy::Image(fine.out_image),
                        fine.gradient_image,
                        fine.image_atlas,
                    ],
                );
            }
            _ => {
                if self.mask_buf.is_none() {
                    // Ligma: made once, rather than for each render
                    static MASK_LUTS: [std::sync::OnceLock<Vec<u8>>; 3] = [const { std::sync::OnceLock::new() }; 3];
                    let index = match fine.aa_config {
                        AaConfig::Msaa16 => 0,
                        AaConfig::Msaa8 => 1,
                        AaConfig::Msaa4 => 2,
                        _ => unreachable!(),
                    };
                    let mask_lut = MASK_LUTS[index]
                        .get_or_init(|| match index {
                            0 => make_mask_lut_16(),
                            1 => make_mask_lut(),
                            _ => make_mask_lut_4(),
                        })
                        .clone();
                    let buf = recording.upload(crate::wgpu_engine::MASK_LUTS[index], mask_lut);
                    self.mask_buf = Some(buf.into());
                }
                let fine_shader = match fine.aa_config {
                    AaConfig::Msaa16 => shaders
                        .fine_msaa16
                        .expect("shaders not configured to support AA mode: msaa16"),
                    AaConfig::Msaa8 => shaders
                        .fine_msaa8
                        .expect("shaders not configured to support AA mode: msaa8"),
                    AaConfig::Msaa4 => shaders
                        .fine_msaa4
                        .expect("shaders not configured to support AA mode: msaa4"),
                    _ => unreachable!(),
                };
                // Ligma: each tile's drawn by one or the other
                let apart = shaders.fine_msaa16_apart.filter(|_| fine.aa_config == AaConfig::Msaa16);
                let mask_buf = self.mask_buf.unwrap();
                let resources = |config_buf| {
                    [
                        config_buf,
                        fine.segments_buf,
                        fine.ptcl_buf,
                        fine.info_bin_data_buf,
                        fine.blend_spill_buf,
                        ResourceProxy::Image(fine.out_image),
                        fine.gradient_image,
                        fine.image_atlas,
                        mask_buf,
                    ]
                };
                recording.dispatch(fine_shader, fine_wg_count, resources(fine.config_buf));
                if let Some(apart) = apart {
                    let pauses = fine.config.pause != 0;
                    let paused = BufferProxy::new(PAUSED_TILES + if pauses { PAUSED_MOST as u64 * PAUSED_SIZE } else { 16 }, if pauses { "vello.paused" } else { "vello.paused_none" });
                    if pauses {
                        recording.clear_first(paused, PAUSED_TILES);
                    }
                    let with = |config_buf| resources(config_buf).into_iter().chain([paused.into()]).collect::<Vec<_>>();
                    recording.dispatch(apart, fine_wg_count, with(fine.config_buf));
                    if pauses {
                        // The tiles put down, from where they are, and the
                        // last time to their end
                        let mut config = fine.config;
                        let mut round = |recording: &mut Recording, name, pause| {
                            config.pause = config.pause & !3 | pause;
                            ResourceProxy::Buffer(recording.upload_uniform(name, bytemuck::bytes_of(&config)))
                        };
                        let (next, last) = (round(recording, "vello.config_next", 2), round(recording, "vello.config_last", 3));
                        let rounds = (fine.config.layout.n_draw_objects / PAUSE_EACH).clamp(2, 64);
                        for index in 1..=rounds {
                            recording.dispatch(apart, (PAUSED_MOST, 1, 1), with(if index < rounds { next } else { last }));
                        }
                        recording.free_resource(next);
                        recording.free_resource(last);
                    }
                    recording.free_buffer(paused);
                }
            }
        }
        // Ligma: fine doesn't touch the bump buffer, so what it holds is
        // what coarse's stages left in it
        if let Some(bump) = self.late_bump.take() {
            recording.download(bump);
        }
        recording.free_resource(fine.config_buf);
        recording.free_resource(fine.tile_buf);
        recording.free_resource(fine.segments_buf);
        recording.free_resource(fine.ptcl_buf);
        if !self.kept && !self.shared_gradients {
            recording.free_resource(fine.gradient_image);
        }
        recording.free_resource(fine.info_bin_data_buf);
        recording.free_resource(fine.blend_spill_buf);
        // TODO: make mask buf persistent
        if let Some(mask_buf) = self.mask_buf.take() {
            recording.free_resource(mask_buf);
        }
    }

    /// Get the output image.
    ///
    /// This is going away, as the caller will add the output image to the bind
    /// map.
    pub fn out_image(&self) -> ImageProxy {
        self.fine_resources.as_ref().unwrap().out_image
    }

    pub fn bump_buf(&self) -> BufferProxy {
        *self
            .fine_resources
            .as_ref()
            .unwrap()
            .bump_buf
            .as_buf()
            .unwrap()
    }

    #[cfg(feature = "debug_layers")]
    pub fn take_captured_buffers(&mut self) -> Option<CapturedBuffers> {
        self.captured_buffers.take()
    }
}
