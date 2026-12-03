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

use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use bmc_wasm_host::startup::prepare_listener;
use bmc_wasm_thin_protocol::{default_socket_path, derive_image_decode_lock_path, derive_log_path};
use clap::Parser;

#[cfg(feature = "profiling")]
#[global_allocator]
static GLOBAL_ALLOCATOR: bmc_render::profile::DeallocationTrackingAllocator =
    bmc_render::profile::DeallocationTrackingAllocator;

/// The compositor spawns the host with its own environment, so a profiling build
/// times its GPU passes while this file exists, which a measurement can touch and remove.
#[cfg(feature = "profiling")]
const GPU_PASS_TIMING_MARKER: &str = "/tmp/bmc-gpu-pass-timing";

// Fixed Deck-maximum staging FBO size. This intentionally stays a process-startup
// constant for now; BMM/BFM viewports fit inside it and render into a sub-region.
const STAGING_MAX_WIDTH: u32 = 1280;
const STAGING_MAX_HEIGHT: u32 = 480;

#[derive(Parser, Debug)]
#[command(about = "bmc-wasm-host - shared multi-widget WASM host")]
struct Args {
    #[arg(long, value_name = "PATH")]
    host_socket: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let socket_path = args.host_socket.unwrap_or_else(default_socket_path);
    let log_path = derive_log_path(&socket_path);
    bmc_wasm_host::logging::init(&log_path)
        .with_context(|| format!("initialize host file logging at {}", log_path.display()))?;

    bmc_render::tree::init_debug_flags();
    #[cfg(feature = "profiling")]
    if std::path::Path::new(GPU_PASS_TIMING_MARKER).exists() {
        bmc_render::tree::enable_gpu_pass_timing();
    }

    tracing::info!(
        socket = %socket_path.display(),
        gpu_pass_timing = bmc_render::tree::gpu_pass_timing_enabled(),
        "starting bmc-wasm-host"
    );

    let start = || -> Result<_> {
        let listener = prepare_listener(&socket_path)?;
        tracing::info!(socket = %socket_path.display(), "listening");

        let (shared, renderer) = bmc_wasm_host::host::SharedHost::init(
            STAGING_MAX_WIDTH,
            STAGING_MAX_HEIGHT,
            derive_image_decode_lock_path(&socket_path),
        )?;
        Ok((listener, shared, renderer))
    };
    let (listener, mut shared, mut renderer) = start().unwrap_or_else(|error| {
        tracing::error!(?error, "host failed to start");
        std::process::exit(1);
    });

    match bmc_wasm_host::main_loop::run(&mut shared, &mut renderer, &listener) {
        Err(error) => {
            tracing::error!(?error, "host exited with FatalError");
            std::process::exit(1);
        }
        Ok(never) => match never {},
    }
}
