# Copyright (C) 2025  Braiins Systems s.r.o.
# Copyright (C) 2026  Braiins Forge s.r.o.
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
# GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program.  If not, see <https://www.gnu.org/licenses/>.
#
# Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
# to grant any party a license to this program, or any part thereof,
# under any terms, and such a grant shall be considered distinct from
# the grant above.

{
  description = "BMC Flake";
  nixConfig.bash-prompt-prefix = "(bmc) ";

  inputs = {
    self.lfs = true;
    nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    nix-source-info.url = "github:BraiinsForge/nix-source-info";
    nixlib.url = "github:BraiinsForge/nix-lib/master";
    nixlib.inputs.nix-source-info.follows = "nix-source-info";

    # uv2nix stack — builds the in-repo Python uv workspace (bmc-tui +
    # bmc-virt harness) from the root uv.lock.
    pyproject-nix = {
      url = "github:pyproject-nix/pyproject.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    uv2nix = {
      url = "github:pyproject-nix/uv2nix";
      inputs.pyproject-nix.follows = "pyproject-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    pyproject-build-systems = {
      url = "github:pyproject-nix/build-system-pkgs";
      inputs.pyproject-nix.follows = "pyproject-nix";
      inputs.uv2nix.follows = "uv2nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, flake-utils, nixlib, pyproject-nix, uv2nix, pyproject-build-systems, ... }:
    flake-utils.lib.eachSystem [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (localSystem:
      let
        pkgs = import nixpkgs {
          inherit localSystem;
          config.allowUnfreePredicate = pkg: builtins.elem (nixpkgs.lib.getName pkg) [
            "acli"
            "acli-unwrapped"
            "corefonts"
          ];
          overlays = [
            nixlib.overlays.default
            (nixlib.mkRustOverlayFromToolchainFile {
              file = ./rust-toolchain.toml;
              sha256 = "sha256-+xUr6Al1wZSqX8aEsq7DpuFOK4Ve/i+qTl+K5uWQ9GM=";
            })
            # The frontend's Node, beside nixpkgs' default rather than replacing it:
            # replacing `nodejs` misses the binary cache for everything built with it.
            (final: prev: {
              nodejsFrontend = prev.nodejs_26;
            })
            # One set for the frontend, so its `fetchPnpmDeps` hashes track a single pnpm.
            (final: prev: {
              pnpmToolchain = {
                inherit (prev) fetchPnpmDeps pnpmConfigHook;
                pnpm = prev.pnpm_12.override { nodejs-slim = prev.nodejs-slim_26; };
              };
            })
          ];
        };

        workspace = import ./workspace.nix { inherit self pkgs; };
        inherit (workspace) commonDeps bmc;
        capture = import ./bmc-wasm-runtime/capture.nix {
          inherit pkgs commonDeps;
          inherit (workspace.bmc) profiles;
          inherit (workspace) wasmExamples wasmWidgetsBundle wasmStackSize;
          inherit (workspace.deps) fonts;
        };
        checks = import ./nix/checks.nix {
          inherit pkgs python-lint-venv intl-cldr-blob intl-tools cldr-json;
          armv7Pkgs = workspace.bmc.armv7-nixpkgs;
          deckPackages = workspace.legacyPackages.deck-packages;
          inherit (workspace.deps) frontend fonts;
          protoPlugins = proto-plugins;
          inherit (workspace.packages) frontendNodeModules wasm-test-runner;
          inherit (workspace.bmc) profiles crates;
          inherit (workspace) wasmExamples wasmWidgetsBundle wasmStackSize;
          inherit (workspace) wasmWrapperTestPackages;
          inherit (workspace) mkInitArtifacts;
        };
        wasmRegression = import ./nix/wasm-regression.nix {
          inherit pkgs capture;
          inherit (workspace) wasmWidgets wasmWidgetCatalog;
        };
        ast-grep-scan = import ./nix/ast-grep.nix { inherit pkgs; };
        proto-plugins = pkgs.callPackage ./nix/proto-plugins.nix { };
        formatjs-cli = pkgs.callPackage ./nix/intl/formatjs-cli.nix { };
        icu4x-datagen = pkgs.callPackage ./nix/intl/icu4x-datagen.nix { };
        cldr-json = pkgs.callPackage ./nix/intl/cldr-json.nix { };
        unicode-rscd = pkgs.callPackage ./nix/intl/unicode-rscd.nix { };

        # Optimised, as shipped code is: `--markers-for-bin` counts every marker the binary still holds,
        # and an unoptimised one keeps formatter paths `bmc-intl` never reaches, timezone names among them.
        intl-markers = workspace.bmc.profiles.x86_64-debug.buildCrate workspace.bmc.crates.bmc-intl-markers { };
        intl-cldr-blob = pkgs.callPackage ./nix/intl/cldr-blob.nix {
          inherit icu4x-datagen cldr-json unicode-rscd intl-markers;
        };

        # `checks.nix` directly, not `nixlib.braiinschk.<system>`: that output bakes
        # in nixlib's own `pkgs`, whose `just` predates the `default-list` setting.
        content-checks = import "${nixlib}/checks.nix" pkgs {
          mermaid = true;
          justfile = true;
          shell = true;
          config.exclude = [
            "frontend/node_modules/**"
            # Written by `just gen` and checked by the `proto-bindings` check, not by hand.
            "bmc-grpc/src/gen/**"
            "frontend/src/proto/gen/**"
          ];
        };

        # ── Python uv workspace (bmc-tui + bmc-virt harness) ─────────────────
        # Builds the in-repo Python packages from the root uv.lock. The harness
        # venv is consumed by bmc-virt/flake.nix to deploy the guest event
        # daemon; the interpreter follows the nixpkgs default (pkgs.python3).
        pythonWorkspace = uv2nix.lib.workspace.loadWorkspace { workspaceRoot = ./.; };
        pythonOverlay = pythonWorkspace.mkPyprojectOverlay { sourcePreference = "wheel"; };
        pythonSet =
          (pkgs.callPackage pyproject-nix.build.packages { python = pkgs.python3; }).overrideScope
            (pkgs.lib.composeManyExtensions [
              pyproject-build-systems.overlays.default
              pythonOverlay
            ]);
        # The guest daemon's venv: bmc-virt and the bmc-tui it depends on,
        # named so a member added to the workspace does not land in the guest.
        bmc-virt-harness-venv = pythonSet.mkVirtualEnv "bmc-virt-harness" { bmc-virt = [ ]; };

        # Every member, for the scripts whose `#!nix shell` lines run on it.
        python-tools-venv = pythonSet.mkVirtualEnv "python-tools" pythonWorkspace.deps.default;

        # Light venv backing the `bmc-tui` app — bmc-tui alone, without the other members.
        bmc-tui-venv = pythonSet.mkVirtualEnv "bmc-tui" { bmc-tui = [ ]; };

        bmc-tui-app = {
          type = "app";
          program = pkgs.lib.getExe (pkgs.writeShellApplication {
            name = "deck";
            runtimeInputs = [ pkgs.grpcurl ];
            text = ''
              exec ${bmc-tui-venv}/bin/deck "$@"
            '';
          });
        };

        # What `python-lint` type-checks against, so basedpyright resolves the versions
        # `uv.lock` pins rather than whatever the ambient interpreter carries.
        #
        # The members the check's source filter keeps:
        # scripts with its test extra, and the wasm-runtime tools.
        python-lint-venv = pythonSet.mkVirtualEnv "python-lint" {
          bmc-scripts = [ "test" ];
          bmc-wasm-runtime-tools = [ ];
        };

        # The `intl` binary, behind the translator-file apps.
        intl-tools = workspace.bmc.profiles.fast.buildCrate workspace.bmc.crates.bmc-intl-tools { };
        intl-apps = pkgs.callPackage ./nix/intl/apps.nix { inherit formatjs-cli intl-tools; };

        # Local dev shell with Rust + frontend + GUI deps (native only).
        localDevShell = (bmc.profiles.fast.mkShell {
          name = "bmc-local-env";
          packages = (commonDeps.frontendDeps { nodejs = pkgs.nodejsFrontend; inherit (pkgs.pnpmToolchain) pnpm; })
            ++ [
            proto-plugins.protoc-gen-buffa
            proto-plugins.protoc-gen-connect-rust
            formatjs-cli
          ]
            ++ (with pkgs; [
            basedpyright
            buf
            cargo-watch
            e2fsprogs
            ffmpeg-headless
            grpcurl
            just
            mise
            odiff
            python3
            ruff
            util-linux
            uv
          ]);
        }).overrideAttrs (prev: {
          # Reserved for artifacts we do not build ourselves: numpy/matplotlib,
          # pulled in by the harness Python tests via uv, dlopen libstdc++
          # and libz at import time — `just python` needs them on the loader path.
          LD_LIBRARY_PATH =
            pkgs.lib.makeLibraryPath [
              pkgs.stdenv.cc.cc.lib
              pkgs.zlib
            ]
            + ":"
            + (prev.LD_LIBRARY_PATH or "");
          # A tree of this shell's own, or each toolchain rebuilds the other's.
          # Absolute and unconditional: inheriting merges the two, relative scatters them.
          shellHook = (prev.shellHook or "") + ''
            bmcRoot="$(git rev-parse --show-toplevel 2>/dev/null)"
            export CARGO_TARGET_DIR="''${bmcRoot:-$PWD}/.tmp/cargo-target-nix"
            unset bmcRoot
          '';
          # bmc-openwrt/build.rs bakes these into its test binaries as an rpath,
          # keeping the compositor libraries off the loader path.
          BMC_TEST_RPATH = pkgs.lib.makeLibraryPath [
            pkgs.libinput
            pkgs.udev
            pkgs.wayland
            pkgs.libxkbcommon
            # The gallery's scenes dylib reaches bmc-system-overlay, which links gbm.
            pkgs.libgbm
          ];
          CLDR_JSON = cldr-json;
        });

        # Format SVGs with the shared svgo config.
        # fd honors .gitignore, so node_modules/target/.venv are skipped.
        fmt-svg = pkgs.writeShellApplication {
          name = "fmt-svg";
          runtimeInputs = with pkgs; [ fd svgo ];
          text = ''
            fd --extension svg --type f \
               '.' 'bmc-virt' 'bmc-wasm-runtime' 'widgets-wasm' 'bmc-field-schema' \
               'bmc-render' 'system-overlays' 'bmc-gallery' 'assets' \
               --exec-batch svgo --quiet --config svgo.config.js {}
          '';
        };

        # Generic image compression under the given paths (default: cwd). Uses
        # oxipng for PNGs, jpegoptim for JPGs. fd honors .gitignore.
        fmt-images = pkgs.writeShellApplication {
          name = "fmt-images";
          runtimeInputs = with pkgs; [ fd oxipng jpegoptim ];
          text = ''
            paths=("$@")
            [ "''${#paths[@]}" -eq 0 ] && paths=('.')

            fd --extension png --type f \
               '.' "''${paths[@]}" \
               --exec-batch oxipng --zopfli --fast --alpha --strip=safe --opt=max --preserve {}

            # The ISS globe texture is excluded. Its encoding is chosen
            # by a size/PSNR sweep in widgets-wasm/iss-position/tools;
            # another pass here would requantize that choice.
            # Matched by bare name — fd anchors a glob containing '/' to the search root,
            # so a path pattern stops excluding once this runs on a deeper path.
            fd --extension jpg --extension jpeg --type f \
               --exclude 'texture.jpg' \
               '.' "''${paths[@]}" \
               --exec-batch jpegoptim --max=70 --strip-all --threshold=5 {}
          '';
        };

        firmware-index-serve = pkgs.writeShellApplication {
          name = "firmware-index-serve";
          runtimeInputs = with pkgs; [ caddy ];
          runtimeEnv.FIRMWARE_INDEX_SERVE_CONFIG_DIR = ./scripts/firmware-index-serve;
          text = builtins.readFile ./scripts/firmware-index-serve/firmware-index-serve.sh;
        };

        upgrade-server = import ./nix/upgrade-server { inherit pkgs; };

      in
      {
        formatter = nixlib.braiinsfmt.${localSystem} {
          # Code
          nix = true;
          rust = true;
          python = true;
          protobuf = true;
          # Scripts
          shell = true;
          justfile = true;
          # Configs
          toml = true;
          yaml = true;
          # Documents
          html = false;
          markdown = true;
          mermaid = true;
          copyright = true;

          config.exclude = [
            # Frontend formats its own code with Biome; its Markdown is formatted here.
            # `**/` needs a directory between, so each pattern has a top-level twin.
            "frontend/*.{ts,tsx,js,mjs,cjs,json,scss,html,svg,toml}"
            "frontend/**/*.{ts,tsx,js,mjs,cjs,json,scss,html,svg,toml}"
            "frontend/justfile"
            # pnpm writes these.
            "frontend/pnpm-lock.yaml"
            "frontend/pnpm-workspace.yaml"
            # Harness has its own formatter config (bmc-virt/harness/pyproject.toml)
            "bmc-virt/harness/**/*.py"
            # bmc-tui has its own formatter config (bmc-tui/pyproject.toml)
            "bmc-tui/**/*.py"
            # web-probe has its own formatter config (web-probe/pyproject.toml)
            "web-probe/**/*.py"
            # The sweep has its own formatter config (bmc-intl/sweep/pyproject.toml)
            "bmc-intl/sweep/**/*.py"
            # yamlfmt canonicalises folded scalars to a single line (collapsing
            # the readable multi-line `>-` form used for `workspace_lints_ignore`).
            # Skip entirely; CI YAML is stable enough to hand-format.
            ".gitlab-ci.yml"
            # Generated by bmc-widget-codegen; carries no license header
            # (see docs/devel/license-headers.md) and regeneration would
            # drop anything addlicense stamps onto it.
            "*/src/manifest_params.rs"
            # Generated by `just gen`; the same reasons.
            "bmc-grpc/src/gen/*"
          ];
        };

        legacyPackages = workspace.legacyPackages // {
          inherit pkgs;
          inherit (workspace.bmc) armv7-nixpkgs;
        };

        checks =
          # The armv7 cross outputs are CI-only: keep them out of
          # `nix flake check` (full armv7 workspace build + qemu test run).
          # The regression report always builds by design; `wasm-regression`
          # is the gate over it.
          builtins.removeAttrs self.packages.${localSystem} [
            "workspace-deps-armv7"
            "workspace-deps-armv7-musl"
            "bmc-nix-cli-armv7-release"
            "deck-runtime-closure"
            "nextest-armv7"
            "wasm-regression-report"
          ]
          // workspace.checks // builtins.removeAttrs checks [ "deck-runtime-closure" ]
          // { wasm-regression = wasmRegression.check; };

        bmc = workspace.bmc;

        # Per-version init artifacts for the sysupgrade e2e rig
        # (consumed by nix/e2e-artifacts.nix via builtins.getFlake).
        lib = { inherit (workspace) mkInitArtifacts; };

        packages = workspace.packages // {
          inherit formatjs-cli icu4x-datagen;
          # What `just validate` builds in one evaluation: the gates it runs on the tree,
          # and, built for the system checks run on, the checks it only needs to pass.
          validate-gates = pkgs.symlinkJoin {
            name = "validate-gates";
            paths = [ content-checks ast-grep-scan intl-apps.verify ];
          };
          validate-checks = pkgs.linkFarm "validate-checks" (map (name: { inherit name; path = checks.${name}; }) [
            "intl-cldr-data"
            "cargo-deny"
            "cargo-deny-wasm"
            "cargo-deny-wasm-examples"
            "public-widget-assets"
            "docs-wasm"
          ]);
          deck-runtime-closure = checks.deck-runtime-closure;
          wasm-capture = capture.package;
          wasm-stack-usage-report = capture.stackUsageReport;
          wasm-regression-report = wasmRegression.report;
          wasm-examples = capture.wasmExamples;
          wasm-widgets = capture.wasmWidgetsBundle;
          verify-shared-crates = pkgs.writeShellApplication {
            name = "verify-shared-crates";
            runtimeInputs = with pkgs; [ coreutils git getopt jq ];
            text = ''exec ${./scripts/verify_crates.sh} "$@"'';
          };
          check-binary-lfs = pkgs.writeShellApplication {
            name = "check-binary-lfs";
            runtimeInputs = with pkgs; [ file gawk git ];
            text = ''exec ${./scripts/check-binary-lfs.sh} "$@"'';
          };
          bmc-virt-harness = bmc-virt-harness-venv;
          python-tools = python-tools-venv;
          # What web-probe launches: headless Chromium, which runs on the headless shell alone.
          web-probe-browsers = pkgs.playwright-driver.browsers.override {
            withChromium = false;
            withFirefox = false;
            withWebkit = false;
            withFfmpeg = false;
          };
        };

        apps.fmt-svg = {
          type = "app";
          program = pkgs.lib.getExe fmt-svg;
        };

        apps.fmt-images = {
          type = "app";
          program = pkgs.lib.getExe fmt-images;
        };

        apps.wasm-capture = {
          type = "app";
          program = pkgs.lib.getExe capture.package;
        };

        apps.upgrade-server = {
          type = "app";
          program = pkgs.lib.getExe upgrade-server;
        };

        # Single device-tooling entry point:
        # `nix run .#bmc-tui -- <sysupgrade|deploy> …`; `.#deck` is its older name.
        apps.bmc-tui = bmc-tui-app;
        apps.deck = bmc-tui-app;

        # Firmware release index test serving:
        # `nix run .#firmware-index-serve -- <proxy|local>`.
        apps.firmware-index-serve = {
          type = "app";
          program = pkgs.lib.getExe firmware-index-serve;
        };

        # An app, not a check: the script lists files with `git`,
        # which a build sandbox cannot do.
        # As a `checks` entry it was only ever built, never run.
        apps.content-checks = {
          type = "app";
          program = pkgs.lib.getExe content-checks;
        };

        # `nix run .#ast-grep` — structural lints over the working tree.
        apps.ast-grep = {
          type = "app";
          program = pkgs.lib.getExe ast-grep-scan;
        };

        # `nix run .#intl-verify` — translator files current and well-formed.
        apps.intl-verify = {
          type = "app";
          program = pkgs.lib.getExe intl-apps.verify;
        };

        # `nix run .#intl-untranslated` — what this branch leaves untranslated.
        apps.intl-untranslated = {
          type = "app";
          program = pkgs.lib.getExe intl-apps.untranslated;
        };

        # `nix run .#intl-cldr-blob -- LOCALE OUT`
        apps.intl-cldr-blob = {
          type = "app";
          program = pkgs.lib.getExe intl-cldr-blob;
        };

        # default: full local dev (Rust + frontend + GUI, both local and for Deck)
        # armv7-*: ARM cross-compile shells from workspace.nix
        # local: Just for local development, no compiler for Deck
        devShells = workspace.devShells // {
          local = localDevShell;
          default = localDevShell;
        };
      });
}
