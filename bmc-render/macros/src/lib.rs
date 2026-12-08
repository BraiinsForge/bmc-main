// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

#![expect(
    clippy::too_many_lines,
    reason = "asset-embedding macros expand a lot of token-tree assembly inline"
)]

//! Proc macros for compiling and embedding assets at build time.
//!
//! Provides `include_svg!`, `include_bitmap!`, `include_mesh!`,
//! `include_nine_patch!`, `include_skin!`, and `include_audio!`.
//!
//! Each takes the crate root to name the descriptor types through, then the asset path:
//! `include_svg!(bmc_ui, "assets/star.svg")`.
//! The SDK and bmc-render wrap them so their callers write only the path,
//! with `$crate` supplying a root that resolves through any re-export.

mod asset_file;
mod etc1;
mod mesh;

use std::path::{Path, PathBuf};

use bmc_ui::PackageAssetKind;
use bmc_ui::skin::{parse_hex_color, try_parse_nine_patch_insets};
use proc_macro::TokenStream;
use quote::{quote, quote_spanned};
use syn::parse::{Parse, ParseStream};
use syn::{LitStr, Token, parse_macro_input};

/// The crate root the expansion names its types through, then the asset path.
struct AssetInput {
    root: syn::Path,
    path: LitStr,
}

impl Parse for AssetInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let root = input.parse()?;
        input.parse::<Token![,]>()?;
        let path = input.parse()?;
        Ok(Self { root, path })
    }
}

/// Resolve an asset path relative to `CARGO_MANIFEST_DIR`.
///
/// When a `.stories.rs` file is compiled via `#[path = "..."]` from a
/// *different* crate, `CARGO_MANIFEST_DIR` points to the compiling crate,
/// not the source file's crate.  To handle this, we walk up parent
/// directories of `CARGO_MANIFEST_DIR` until we find the file.
fn resolve_asset(rel_path: &str) -> PathBuf {
    find_asset(rel_path).unwrap_or_else(|| {
        panic!(
            "asset not found: `{rel_path}` (searched from `{}`)",
            manifest_dir()
        )
    })
}

fn find_asset(rel_path: &str) -> Option<PathBuf> {
    let manifest_dir = manifest_dir();
    let base = Path::new(&manifest_dir);

    // Try the direct path first (normal case)
    let direct = base.join(rel_path);
    if direct.exists() {
        return Some(direct);
    }

    // Walk up parent directories (handles cross-crate #[path] includes)
    let mut dir = base.to_path_buf();
    while dir.pop() {
        let candidate = dir.join(rel_path);
        if candidate.exists() {
            return Some(candidate);
        }
    }

    None
}

fn manifest_dir() -> String {
    std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| panic!("CARGO_MANIFEST_DIR not set"))
}

/// Build a stable asset tag from the crate and normalized macro path.
///
/// Two crates that ship an asset with the same filename register under
/// different tags, so they don't alias in the host's shared registry.
fn asset_tag(rel_path: &str) -> String {
    let crate_name = std::env::var("CARGO_PKG_NAME").unwrap_or_else(|_| "unknown".to_owned());
    let mut components = Vec::new();
    for component in Path::new(rel_path).components() {
        match component {
            std::path::Component::Normal(value) => components.push(value.to_string_lossy()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                assert!(
                    components.pop().is_some(),
                    "asset path escapes its lexical root: `{rel_path}`"
                );
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                panic!("asset path must be relative: `{rel_path}`");
            }
        }
    }
    format!("{crate_name}::{}", components.join("/"))
}

fn static_asset_source(
    root: &syn::Path,
    kind: PackageAssetKind,
    logical_name: &str,
    payload: &[u8],
    native_data: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    let record = bmc_wasm_assets::encode_record(kind, logical_name, payload)
        .expect("BUG: validated macro asset must fit the package record format");
    let id = bmc_wasm_assets::package_asset_id(kind, payload);
    let record_len = record.len();
    let id_bytes = id.as_bytes();
    let package_kind = match kind {
        PackageAssetKind::Svg => quote!(#root::PackageAssetKind::Svg),
        PackageAssetKind::Bitmap => quote!(#root::PackageAssetKind::Bitmap),
        PackageAssetKind::Mesh => quote!(#root::PackageAssetKind::Mesh),
        PackageAssetKind::Audio => quote!(#root::PackageAssetKind::Audio),
    };
    quote! {
        {
            #[cfg(target_arch = "wasm32")]
            {
                // Do not add `#[used]`: it copies the framed payload into linear memory.
                // `ensure_payloads_absent_from_linear_memory` rejects that during packaging.
                #[expect(dead_code)]
                #[unsafe(link_section = "bmc_assets_v1")]
                static _PACKAGE_ASSET: [u8; #record_len] = [#(#record),*];
                static _PACKAGE_ASSET_REF: #root::PackageAssetRef =
                    #root::PackageAssetRef::new(
                        #package_kind,
                        #root::PackageAssetId::from_bytes([#(#id_bytes),*]),
                    );
                #root::PackageSource::new(&_PACKAGE_ASSET_REF)
            }
            #[cfg(not(target_arch = "wasm32"))]
            #root::EmbeddedSource::new(#native_data)
        }
    }
}

/// Package a PNG (or other raster image) as a `Bitmap` at compile time.
///
/// WASM packaging extracts the raw file for host-side decoding. Native builds
/// retain the bytes for storybook rendering.
///
/// # Usage
///
/// ```ignore
/// const FALCON_9: Bitmap = include_bitmap!(bmc_ui, "assets/falcon-9.png");
/// ```
///
/// The path is resolved relative to the crate's `CARGO_MANIFEST_DIR`,
/// with fallback to parent directories for cross-crate story files.
#[proc_macro]
pub fn include_bitmap(input: TokenStream) -> TokenStream {
    let AssetInput {
        root,
        path: path_lit,
    } = parse_macro_input!(input as AssetInput);
    let rel_path = path_lit.value();

    let full_path = resolve_asset(&rel_path);
    let abs_path = full_path.display().to_string();
    let name = asset_tag(&rel_path);
    let payload = match asset_file::read(&full_path, path_lit.span()) {
        Ok(payload) => payload,
        Err(error) => return error.to_compile_error().into(),
    };
    let source = static_asset_source(
        &root,
        PackageAssetKind::Bitmap,
        &name,
        &payload,
        &quote! { include_bytes!(#abs_path) },
    );

    let expanded = quote! {
        {
            const _TRACK: &[u8] = include_bytes!(#abs_path);
            #root::Bitmap {
                source: #source,
                name: #name,
            }
        }
    };

    expanded.into()
}

/// Package an audio file (WAV, OGG, MP3) as an `Audio` asset at compile time.
///
/// WASM packaging extracts the raw file for host-side decoding. Native builds
/// retain the bytes.
///
/// # Usage
///
/// ```ignore
/// const TICK: Audio = include_audio!(bmc_ui, "assets/sounds/tick.wav");
/// ```
///
/// The path is resolved relative to the crate's `CARGO_MANIFEST_DIR`,
/// with fallback to parent directories for cross-crate story files.
#[proc_macro]
pub fn include_audio(input: TokenStream) -> TokenStream {
    let AssetInput {
        root,
        path: path_lit,
    } = parse_macro_input!(input as AssetInput);
    let rel_path = path_lit.value();

    let full_path = resolve_asset(&rel_path);
    let abs_path = full_path.display().to_string();
    let name = asset_tag(&rel_path);
    let payload = match asset_file::read(&full_path, path_lit.span()) {
        Ok(payload) => payload,
        Err(error) => return error.to_compile_error().into(),
    };
    let source = static_asset_source(
        &root,
        PackageAssetKind::Audio,
        &name,
        &payload,
        &quote! { include_bytes!(#abs_path) },
    );

    let expanded = quote! {
        {
            const _TRACK: &[u8] = include_bytes!(#abs_path);
            #root::Audio {
                source: #source,
                name: #name,
            }
        }
    };

    expanded.into()
}

/// Package a glTF 2.0 binary (.glb) mesh at compile time.
///
/// Parses the mesh, validates it against hardware constraints (triangle count,
/// vertex count, texture size), quantizes vertices, and packs everything into
/// an optimized binary format. The host uploads VBO/IBO/texture to GPU on
/// first registration.
///
/// # Compile-time validation
///
/// Produces clear `compile_error!` if:
/// - Triangle count > 5,000
/// - Vertex count > 65,535
/// - Missing normals
/// - Texture dimensions not power-of-2
/// - Texture > 1024x1024
/// - Non-triangulated faces
///
/// With the `deferred-mesh-errors` feature, a mesh that fails any of these
/// compiles anyway: `Draw::mesh` draws the error where the mesh would be,
/// and the call site gets a warning.
///
/// # Usage
///
/// ```ignore
/// static SUZANNE: Mesh = include_mesh!(bmc_ui, "assets/suzanne.glb");
/// ```
///
/// The path is resolved relative to the crate's `CARGO_MANIFEST_DIR`,
/// with fallback to parent directories for cross-crate story files.
#[proc_macro]
pub fn include_mesh(input: TokenStream) -> TokenStream {
    let AssetInput {
        root,
        path: path_lit,
    } = parse_macro_input!(input as AssetInput);
    // A pointer is a checkout without git-lfs, not a mesh to fix in the gallery, so it never defers.
    // Any other read error is the mesh's own, and packing it below reports it.
    if let Some(glb_path) = find_asset(&path_lit.value()) {
        let msdf_png_path = mesh::msdf_png_path(&glb_path);
        for path in [glb_path, msdf_png_path] {
            if let Ok(bytes) = std::fs::read(&path)
                && let Err(error) = asset_file::refuse_pointer(&path, &bytes, path_lit.span())
            {
                return error.to_compile_error().into();
            }
        }
    }
    let packed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        include_mesh_impl(&root, &path_lit)
    }))
    .unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("packing the mesh panicked");
        Err(syn::Error::new(path_lit.span(), message))
    });
    match packed {
        Ok(stream) => stream.into(),
        Err(e) if cfg!(feature = "deferred-mesh-errors") => {
            failed_mesh(&root, &path_lit, &e).into()
        }
        Err(e) => e.to_compile_error().into(),
    }
}

/// A mesh that `Draw::mesh` shows as `error` in the space it would have filled.
///
/// The call to a deprecated function makes the failure a warning at the call site,
/// which a lint run that denies warnings still fails on.
/// It is warned locally, since the workspace and the gallery allow `deprecated`.
fn failed_mesh(
    root: &syn::Path,
    path_lit: &LitStr,
    error: &syn::Error,
) -> proc_macro2::TokenStream {
    let rel_path = path_lit.value();
    let message = format!("include_mesh!({rel_path:?}) failed: {error}");
    let name = asset_tag(&rel_path);
    let source = static_asset_source(root, PackageAssetKind::Mesh, &name, &[], &quote! { &[] });
    quote_spanned! {path_lit.span()=>
        {
            #[deprecated(note = #message)]
            const fn include_mesh_failed() {}
            #[warn(deprecated)]
            const _: () = include_mesh_failed();
            #root::Mesh {
                source: #source,
                face_normals: &[],
                name: #name,
                error: Some(#message),
            }
        }
    }
}

fn include_mesh_impl(root: &syn::Path, path_lit: &LitStr) -> syn::Result<proc_macro2::TokenStream> {
    let span = path_lit.span();
    let rel_path = path_lit.value();
    let full_path = resolve_asset(&rel_path);
    let abs_path = full_path.display().to_string();

    if !full_path.exists() {
        return Err(syn::Error::new(
            span,
            format!("mesh file not found: {abs_path}"),
        ));
    }

    let (packed, face_normals, extra_tracked_paths) = mesh::pack_mesh(&full_path, span)?;
    let name = asset_tag(&rel_path);
    let source = static_asset_source(
        root,
        PackageAssetKind::Mesh,
        &name,
        &packed,
        &quote! { &[#(#packed),*] },
    );

    // Generate face_normals as &[[f32; 3]] literal
    let normal_arrays = face_normals.iter().map(|[x, y, z]| {
        quote! { [#x, #y, #z] }
    });

    // Emit one `include_bytes!` per sidecar so cargo's dep-info tracks
    // them — without this the proc macro is a black box and edits to
    // `<stem>.msdf.{png,json}` don't trigger recompilation.
    let extra_tracks = extra_tracked_paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let path_str = path.to_str().ok_or_else(|| {
                syn::Error::new(span, format!("non-utf8 sidecar path: {}", path.display()))
            })?;
            let ident = quote::format_ident!("_TRACK_{}", i);
            Ok(quote! { const #ident: &[u8] = include_bytes!(#path_str); })
        })
        .collect::<syn::Result<Vec<_>>>()?;

    Ok(quote! {
        {
            const _TRACK: &[u8] = include_bytes!(#abs_path);
            #(#extra_tracks)*
            #root::Mesh {
                source: #source,
                face_normals: &[#(#normal_arrays),*],
                name: #name,
                error: None,
            }
        }
    })
}

/// Compile an SVG file into compact binary path data at build time.
///
/// The SVG is parsed by usvg which simplifies all elements (rects, circles,
/// transforms, CSS, etc.) into absolute bezier paths. The result is a compact
/// binary format that the host runtime converts into FemtoVG `Path` objects.
///
/// # Usage
///
/// ```ignore
/// const STAR: Svg = include_svg!(bmc_ui, "assets/star.svg");
/// ```
///
/// The path is resolved relative to the crate's `CARGO_MANIFEST_DIR`,
/// with fallback to parent directories for cross-crate story files.
/// Cargo tracks the SVG file for recompilation when it changes.
///
/// # Winding
///
/// Wind outlines counter-clockwise and their holes clockwise, as on screen.
/// FemtoVG fades a contour's anti-aliasing fringe outward only for that direction,
/// so a clockwise outline draws about a pixel fatter all round
/// and closes the small cutouts of an icon drawn at 16–32 px.
/// Reversing the path's segments fixes it without changing the shape.
#[proc_macro]
pub fn include_svg(input: TokenStream) -> TokenStream {
    let AssetInput {
        root,
        path: path_lit,
    } = parse_macro_input!(input as AssetInput);
    let rel_path = path_lit.value();

    let full_path = resolve_asset(&rel_path);
    let abs_path = full_path.display().to_string();

    let svg_data = std::fs::read_to_string(&full_path)
        .unwrap_or_else(|e| panic!("failed to read SVG `{}`: {e}", full_path.display()));

    let compiled = bmc_svg_compiler::compile_svg(&svg_data);
    let name = asset_tag(&rel_path);
    let source = static_asset_source(
        &root,
        PackageAssetKind::Svg,
        &name,
        &compiled,
        &quote! { &[#(#compiled),*] },
    );
    let header_width = f32::from_le_bytes(
        compiled[..4]
            .try_into()
            .expect("BUG: compiled SVG header contains width"),
    );
    let header_height = f32::from_le_bytes(
        compiled[4..8]
            .try_into()
            .expect("BUG: compiled SVG header contains height"),
    );
    let (viewbox_width, viewbox_height) = if header_width > 0.0 && header_height > 0.0 {
        (header_width, header_height)
    } else {
        (1.0, 1.0)
    };

    // Emit const-compatible expression.
    // The include_bytes! ensures Cargo recompiles when the SVG file changes.
    let expanded = quote! {
        {
            const _TRACK: &[u8] = include_bytes!(#abs_path);
            #root::Svg {
                source: #source,
                name: #name,
                viewbox: (#viewbox_width, #viewbox_height),
            }
        }
    };

    expanded.into()
}

/// Package a `.9.png` (Android 9-patch) file at compile time.
///
/// The macro decodes the 1px black-pixel border that encodes stretchable regions,
/// strips it, re-encodes the inner bitmap as PNG, and emits a package descriptor
/// with the computed insets.
///
/// # Usage
///
/// ```ignore
/// const BUTTON_BG: NinePatchAsset = include_nine_patch!(bmc_ui, "assets/button.9.png");
/// ```
///
/// The path is resolved relative to the crate's `CARGO_MANIFEST_DIR`,
/// with fallback to parent directories for cross-crate story files.
/// At runtime, call `ensure_nine_patch_registered(&BUTTON_BG)` to get a `NinePatch`
/// with a host-registered bitmap ID.
#[proc_macro]
pub fn include_nine_patch(input: TokenStream) -> TokenStream {
    include_nine_patch_impl(input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn include_nine_patch_impl(input: TokenStream) -> syn::Result<proc_macro2::TokenStream> {
    let AssetInput {
        root,
        path: path_lit,
    } = syn::parse(input)?;
    let rel_path = path_lit.value();
    let span = path_lit.span();

    let full_path = resolve_asset(&rel_path);

    let file_data = asset_file::read(&full_path, span)?;

    let img = image::load_from_memory(&file_data).map_err(|e| {
        syn::Error::new(
            span,
            format!("failed to decode .9.png `{}`: {e}", full_path.display()),
        )
    })?;
    let rgba = img.to_rgba8();
    let (full_w, full_h) = (rgba.width(), rgba.height());

    let insets = try_parse_nine_patch_insets(full_w, full_h, |x, y| rgba.get_pixel(x, y).0)
        .map_err(|e| syn::Error::new(span, format!(".9.png `{}`: {e}", full_path.display())))?;
    let left = insets.left;
    let right = insets.right;
    let top = insets.top;
    let bottom = insets.bottom;

    // try_parse_nine_patch_insets enforces full_w >= 3 && full_h >= 3,
    // so these subtractions cannot underflow.
    let inner_w = full_w - 2;
    let inner_h = full_h - 2;

    // Extract inner bitmap and re-encode as PNG
    let inner = image::imageops::crop_imm(&rgba, 1, 1, inner_w, inner_h).to_image();
    let mut png_bytes: Vec<u8> = Vec::new();
    inner
        .write_with_encoder(image::codecs::png::PngEncoder::new(std::io::Cursor::new(
            &mut png_bytes,
        )))
        .map_err(|e| syn::Error::new(span, format!("failed to re-encode inner bitmap: {e}")))?;

    let png_data = png_bytes.as_slice();

    let abs_path = full_path.display().to_string();
    let name = asset_tag(&rel_path);
    let source = static_asset_source(
        &root,
        PackageAssetKind::Bitmap,
        &name,
        &png_bytes,
        &quote! { &[#(#png_data),*] },
    );

    Ok(quote! {
        {
            // Track the source file for recompilation
            const _TRACK: &[u8] = include_bytes!(#abs_path);
            #root::NinePatchAsset {
                source: #source,
                name: #name,
                left: #left,
                top: #top,
                right: #right,
                bottom: #bottom,
            }
        }
    })
}

/// Embed a skin at compile time as a `Skin` with named assets.
///
/// Accepts either a **zip file** or an **uncompressed directory** containing
/// `.png` / `.9.png` files and an optional `skin.toml`. Nine-patch files have
/// their 1px border parsed and stripped; plain PNGs get zero insets.
/// Asset names are filenames without extension (and without `.9` suffix).
///
/// # Usage
///
/// ```ignore
/// const MY_SKIN: Skin = include_skin!(bmc_ui, "assets/my-skin.zip");
/// // — or for easier development —
/// const MY_SKIN: Skin = include_skin!(bmc_ui, "assets/my-skin/");
/// // later: MY_SKIN.get("button_normal") → NinePatch
/// ```
///
/// The path is resolved relative to the crate's `CARGO_MANIFEST_DIR`,
/// with fallback to parent directories for cross-crate story files.
#[proc_macro]
pub fn include_skin(input: TokenStream) -> TokenStream {
    include_skin_impl(input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn include_skin_impl(input: TokenStream) -> syn::Result<proc_macro2::TokenStream> {
    let AssetInput {
        root,
        path: path_lit,
    } = syn::parse(input)?;
    let rel_path = path_lit.value();
    let span = path_lit.span();

    let full_path = resolve_asset(&rel_path);

    let (files, meta) = if full_path.is_dir() {
        load_skin_from_dir(&full_path, span)?
    } else {
        load_skin_from_zip(&full_path)
    };

    let skin_name = meta
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            syn::Error::new(
                span,
                format!(
                    "skin.toml missing required top-level `name` field in `{}`",
                    full_path.display()
                ),
            )
        })?
        .to_string();
    let skin_description = meta
        .get("description")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            syn::Error::new(
                span,
                format!(
                    "skin.toml missing required top-level `description` field in `{}`",
                    full_path.display()
                ),
            )
        })?
        .to_string();

    // Parse [palette] section — freeform string→color map.
    let palette_entries: Vec<(String, u32)> = meta
        .get("palette")
        .and_then(|v| v.as_table())
        .map(|table| {
            table
                .iter()
                .filter_map(|(key, value)| {
                    let hex = value.as_str()?;
                    let color =
                        parse_hex_color(hex, &format!("skin.toml [palette].{key}")).to_u32();
                    Some((key.clone(), color))
                })
                .collect()
        })
        .unwrap_or_default();

    let palette_tokens: Vec<_> = palette_entries
        .iter()
        .map(|(key, color)| {
            quote! {
                (#key, #root::Color::from_raw(#color))
            }
        })
        .collect();

    let assets = process_skin_files(&files, &meta, span)?;

    let base_name = asset_tag(&rel_path);
    let asset_tokens: Vec<_> = assets
        .iter()
        .map(
            |(name, data, left, top, right, bottom, width, height, color)| {
                let data_slice = data.as_slice();
                let logical_name = format!("{base_name}::{name}");
                let source = static_asset_source(
                    &root,
                    PackageAssetKind::Bitmap,
                    &logical_name,
                    data,
                    &quote! { &[#(#data_slice),*] },
                );
                quote! {
                    #root::SkinAsset {
                        name: #name,
                        source: #source,
                        left: #left,
                        top: #top,
                        right: #right,
                        bottom: #bottom,
                        width: #width,
                        height: #height,
                        color: #root::Color::from_raw(#color),
                    }
                }
            },
        )
        .collect();

    let abs_path = full_path.display().to_string();

    let expanded: proc_macro2::TokenStream = if full_path.is_dir() {
        // For directories, track skin.toml and all PNG files for recompilation.
        let mut track_tokens = Vec::new();
        for (name, _) in &files {
            let file_path = full_path.join(name);
            let file_path_str = file_path.to_str().expect("BUG: non-UTF-8 path");
            track_tokens.push(quote! {
                const _: &[u8] = include_bytes!(#file_path_str);
            });
        }
        let toml_path = full_path.join("skin.toml");
        if toml_path.exists() {
            let toml_path_str = toml_path.to_str().expect("BUG: non-UTF-8 path");
            track_tokens.push(quote! {
                const _: &[u8] = include_bytes!(#toml_path_str);
            });
        }
        quote! {
            {
                #(#track_tokens)*
                #root::Skin {
                    name: #skin_name,
                    description: #skin_description,
                    palette: &[#(#palette_tokens),*],
                    assets: &[#(#asset_tokens),*]
                }
            }
        }
    } else {
        quote! {
            {
                const _TRACK: &[u8] = include_bytes!(#abs_path);
                #root::Skin {
                    name: #skin_name,
                    description: #skin_description,
                    palette: &[#(#palette_tokens),*],
                    assets: &[#(#asset_tokens),*]
                }
            }
        }
    };

    Ok(expanded)
}

/// Raw skin file: `(filename, bytes)`.
type SkinFile = (String, Vec<u8>);
/// Parsed asset: `(name, png_bytes, left, top, right, bottom, width, height, color)`.
type SkinAssetData = (String, Vec<u8>, u16, u16, u16, u16, u16, u16, u32);

fn load_skin_from_zip(
    path: &std::path::Path,
) -> (Vec<SkinFile>, toml::map::Map<String, toml::Value>) {
    let file_data = std::fs::read(path)
        .unwrap_or_else(|e| panic!("failed to read skin zip `{}`: {e}", path.display()));

    let cursor = std::io::Cursor::new(&file_data);
    let mut archive = zip::ZipArchive::new(cursor)
        .unwrap_or_else(|e| panic!("failed to open skin zip `{}`: {e}", path.display()));

    // Parse skin.toml if present — per-asset metadata (color, etc.)
    let meta: toml::map::Map<String, toml::Value> = (|| {
        let mut toml_entry = archive.by_name("skin.toml").ok()?;
        let mut toml_str = String::new();
        std::io::Read::read_to_string(&mut toml_entry, &mut toml_str).ok()?;
        toml_str.parse::<toml::Table>().ok()
    })()
    .unwrap_or_default();

    // Only collect image files
    let mut files = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .unwrap_or_else(|e| panic!("failed to read zip entry {i}: {e}"));
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .unwrap_or_else(|e| panic!("failed to read zip entry {i} name: {e}"))
            .into_owned();
        if !std::path::Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            continue;
        }
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut data)
            .unwrap_or_else(|e| panic!("failed to read zip entry `{name}`: {e}"));
        files.push((name, data));
    }
    (files, meta)
}

fn load_skin_from_dir(
    dir: &std::path::Path,
    span: proc_macro2::Span,
) -> syn::Result<(Vec<SkinFile>, toml::map::Map<String, toml::Value>)> {
    // Parse skin.toml if present — per-asset metadata (color, etc.)
    let meta: toml::map::Map<String, toml::Value> = (|| {
        let toml_str = std::fs::read_to_string(dir.join("skin.toml")).ok()?;
        toml_str.parse::<toml::Table>().ok()
    })()
    .unwrap_or_default();

    let mut files = Vec::new();
    let entries = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read skin dir `{}`: {e}", dir.display()));
    let mut names: Vec<_> = entries
        .filter_map(std::result::Result::ok)
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        })
        .collect();
    names.sort_by_key(std::fs::DirEntry::file_name);

    for entry in names {
        let name = entry.file_name().to_string_lossy().into_owned();
        let data = asset_file::read(&entry.path(), span)?;
        files.push((name, data));
    }
    Ok((files, meta))
}

fn process_skin_files(
    files: &[SkinFile],
    meta: &toml::map::Map<String, toml::Value>,
    span: proc_macro2::Span,
) -> syn::Result<Vec<SkinAssetData>> {
    let mut assets = Vec::new();

    for (entry_name, entry_bytes) in files {
        // Only process image files
        let is_nine_patch = entry_name.ends_with(".9.png");

        // Derive asset name: strip path prefix, remove extension
        let file_stem = std::path::Path::new(entry_name)
            .file_name()
            .expect("BUG: entry has no filename")
            .to_str()
            .expect("BUG: entry filename is not UTF-8");
        let asset_name = if is_nine_patch {
            file_stem
                .strip_suffix(".9.png")
                .expect("BUG: suffix mismatch")
        } else {
            file_stem
                .strip_suffix(".png")
                .expect("BUG: suffix mismatch")
        };

        // Look up per-asset metadata from skin.toml [assets.<name>]
        let assets_table = meta.get("assets").and_then(|v| v.as_table());
        let color = assets_table
            .and_then(|t| t.get(asset_name))
            .and_then(|v| v.as_table())
            .and_then(|t| t.get("color"))
            .and_then(|v| v.as_str())
            .map_or(0, |hex| {
                parse_hex_color(hex, &format!("skin.toml [{asset_name}]")).to_u32()
            });

        if is_nine_patch {
            let img = image::load_from_memory(entry_bytes).map_err(|e| {
                syn::Error::new(span, format!("failed to decode `{entry_name}`: {e}"))
            })?;
            let rgba = img.to_rgba8();
            let (full_w, full_h) = (rgba.width(), rgba.height());

            let insets = try_parse_nine_patch_insets(full_w, full_h, |x, y| rgba.get_pixel(x, y).0)
                .map_err(|e| syn::Error::new(span, format!("`{entry_name}`: {e}")))?;

            // try_parse_nine_patch_insets enforces full_w >= 3 && full_h >= 3,
            // so these subtractions cannot underflow.
            let inner_w = full_w - 2;
            let inner_h = full_h - 2;
            let inner = image::imageops::crop_imm(&rgba, 1, 1, inner_w, inner_h).to_image();
            let mut png_bytes: Vec<u8> = Vec::new();
            inner
                .write_with_encoder(image::codecs::png::PngEncoder::new(std::io::Cursor::new(
                    &mut png_bytes,
                )))
                .map_err(|e| {
                    syn::Error::new(span, format!("failed to re-encode `{entry_name}`: {e}"))
                })?;

            let inner_w_u16 = u16::try_from(inner_w).map_err(|_| {
                syn::Error::new(
                    span,
                    format!("`{entry_name}` inner width {inner_w} exceeds u16::MAX"),
                )
            })?;
            let inner_h_u16 = u16::try_from(inner_h).map_err(|_| {
                syn::Error::new(
                    span,
                    format!("`{entry_name}` inner height {inner_h} exceeds u16::MAX"),
                )
            })?;

            assets.push((
                asset_name.to_string(),
                png_bytes,
                insets.left,
                insets.top,
                insets.right,
                insets.bottom,
                inner_w_u16,
                inner_h_u16,
                color,
            ));
        } else {
            let img = image::load_from_memory(entry_bytes).map_err(|e| {
                syn::Error::new(span, format!("failed to decode `{entry_name}`: {e}"))
            })?;
            let img_w = img.width();
            let img_h = img.height();
            let img_w_u16 = u16::try_from(img_w).map_err(|_| {
                syn::Error::new(
                    span,
                    format!("`{entry_name}` width {img_w} exceeds u16::MAX"),
                )
            })?;
            let img_h_u16 = u16::try_from(img_h).map_err(|_| {
                syn::Error::new(
                    span,
                    format!("`{entry_name}` height {img_h} exceeds u16::MAX"),
                )
            })?;
            assets.push((
                asset_name.to_string(),
                entry_bytes.clone(),
                0,
                0,
                0,
                0,
                img_w_u16,
                img_h_u16,
                color,
            ));
        }
    }
    Ok(assets)
}
