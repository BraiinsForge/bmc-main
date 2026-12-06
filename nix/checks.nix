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

{ pkgs
, armv7Pkgs
, python-lint-venv
, intl-cldr-blob
, intl-tools
, cldr-json
, profiles
, crates
, deckPackages
, frontend
, fonts
, protoPlugins
, frontendNodeModules
, wasm-test-runner
, wasmExamples
, wasmWidgetsBundle
, wasmStackSize
, wasmWrapperTestPackages
, mkInitArtifacts
,
}:

let
  lib = pkgs.lib;
  # Cargo config spells the stack size out again because the target-specific
  # environment variable replaces its rustflags array rather than merging it.
  wasmStackConfig = ../.cargo/config.toml;
  examplesCargoConfig = ../widgets-wasm-examples + "/.cargo/config.toml";
  widgetsCargoConfig = ../widgets-wasm + "/.cargo/config.toml";
  configuredStackSize = config:
    let
      sizes = lib.filter (match: match != null)
        (map (line: builtins.match ".*-zstack-size=([0-9]+).*" line)
          (lib.splitString "\n" (builtins.readFile config)));
    in
    if sizes == [ ] then null else lib.toInt (lib.head (lib.head sizes));
  publicAsset = import ./public-asset.nix { inherit lib; };
  publicAssetManifest = ./test-data/public-assets/manifest.json;
  publicJpg = publicAsset.mkPublicIcon publicAssetManifest "icon.jpg";
  publicJpeg = publicAsset.mkPublicIcon publicAssetManifest "icon.jpeg";
  rejects = value: !(builtins.tryEval (builtins.deepSeq value true)).success;
  parseProtocolMajor = pkgs.callPackage ./protocol-major.nix { };
  launcher = deckPackages.core.pkg.wasmLauncher;
  wasmHost = deckPackages.core.pkg.wasmHost;
  bmcSystemConfig = deckPackages.core.pkg.bmcSystemConfig;
  profileWrapper = deckPackages.widget-clock.pkg;
  bakedWrapper = wasmWrapperTestPackages.baked;
  bakedHost = wasmWrapperTestPackages.host;
  inherit (wasmWrapperTestPackages) mkWasmLauncher;
  serviceLib = import ./service.nix { inherit pkgs lib; };
  fakeThin = pkgs.writeShellApplication {
    name = "bmc-wasm-thin";
    text = "exit 0";
  };
  changedThin = pkgs.writeShellApplication {
    name = "bmc-wasm-thin";
    text = "exit 1";
  };
  fakeHost = pkgs.writeShellApplication {
    name = "bmc-wasm-host";
    text = "exit 0";
  };
  changedHost = pkgs.writeShellApplication {
    name = "bmc-wasm-host";
    text = "exit 1";
  };
  dependencyLauncher = mkWasmLauncher { thin = fakeThin; };
  thinChangedLauncher = mkWasmLauncher { thin = changedThin; };
  mkDependencyService = dependsOn: serviceLib.mkOpenWrtService {
    name = "dependency-test";
    start = 63;
    inherit dependsOn;
  };
  noDependencyService = mkDependencyService [ ];
  dependencyService = mkDependencyService [ dependencyLauncher fakeHost ];
  hostChangedService = mkDependencyService [ dependencyLauncher changedHost ];
  thinChangedService = mkDependencyService [ thinChangedLauncher fakeHost ];
  orderedDependencyService = mkDependencyService [ fakeThin fakeHost ];
  productionDependencyService = mkDependencyService [ launcher wasmHost bmcSystemConfig ];
  deckRuntimePackages =
    assert lib.assertMsg (builtins.hasAttr "bos-avahi" deckPackages)
      "bos-avahi no longer exists; remove its Deck runtime closure exclusion";
    builtins.removeAttrs deckPackages [
      "bmc-frontend" # Development-only frontend wrapper.
      "bos-avahi" # Deprecated; its closure contains forbidden packages and will be removed soon.
    ];
  deckRuntimeClosure = pkgs.closureInfo {
    rootPaths = lib.mapAttrsToList (_: package: package.pkg) deckRuntimePackages;
  };
  forbiddenDeckRuntimePackages = map lib.getName (with armv7Pkgs; [
    hwdata
    libglvnd
    libpciaccess
    libx11
    libxcb
    lua5_4
    ncurses
    readline
    seatd
    systemd
    xkeyboard_config
  ]);
  forbiddenDeckRuntimePattern = lib.concatStringsSep "|" forbiddenDeckRuntimePackages;

  productionCrates = {
    inherit (crates) bmc bmc-openwrt wasm-thin wasm-host;
  };
  productionSourceFiles = lib.unique (lib.concatLists (lib.mapAttrsToList
    (_: crate: (profiles.fast.buildCrate crate { }).srcFiles)
    productionCrates));
  expectedProductionRoots = [
    "bmc/Cargo.toml"
    "bmc-openwrt/Cargo.toml"
    "bmc-wasm-thin/Cargo.toml"
    "bmc-wasm-host/Cargo.toml"
  ];
  forbiddenSourceRoots = [ "widgets" "widgets-wasm" "widgets-wasm-examples" "migrators" ];
  isUnder = root: path: path == root || lib.hasPrefix "${root}/" path;
  sourceBoundaryViolations = builtins.filter
    (path: builtins.any (root: isUnder root path) forbiddenSourceRoots)
    productionSourceFiles;
  leafCrateLeaks = builtins.filter
    (isUnder "bmc-widget-manifest-tests")
    productionSourceFiles;
  licenseHeaderExtensions = lib.filter (extension: extension != "")
    (lib.splitString "\n" (builtins.readFile ../scripts/license_header_extensions.txt));
in
{
  deck-runtime-closure = pkgs.runCommand "deck-runtime-closure" { } ''
    if grep -E "/[0-9a-z]{32}-(${forbiddenDeckRuntimePattern})(-|$)" ${deckRuntimeClosure}/store-paths; then
      echo "forbidden package entered the active Deck runtime closure (bos-avahi excluded)" >&2
      exit 1
    fi
    # Only the host's baked BMC_FONTS_DIR brings the faces along.
    if ! grep -qFx '${fonts}' ${deckRuntimeClosure}/store-paths; then
      echo "the font store path is missing from the Deck runtime closure" >&2
      exit 1
    fi
    if [ -n "$(find -L ${frontend} -type f -name '*.map' -print -quit)" ]; then
      echo "production frontend contains source maps" >&2
      exit 1
    fi
    if grep -R -l 'sourceMappingURL' ${frontend}; then
      echo "production frontend contains source map references" >&2
      exit 1
    fi
    touch $out
  '';

  production-widget-source-boundary =
    assert lib.assertMsg
      (builtins.all (path: builtins.elem path productionSourceFiles) expectedProductionRoots)
      "production source-boundary check is missing an expected crate root";
    assert lib.assertMsg (sourceBoundaryViolations == [ ])
      "widget sources leaked into a production closure: ${builtins.toJSON sourceBoundaryViolations}";
    assert lib.assertMsg (leafCrateLeaks == [ ])
      "bmc-widget-manifest-tests leaked into a production closure";
    pkgs.runCommand "production-widget-source-boundary" { } ''
      touch $out
    '';

  service-depends-on =
    assert rejects (serviceLib.mkOpenWrtService {
      name = "variables-collision";
      start = 63;
      variables.DEPENDS_ON = "invalid";
    }).name;
    assert rejects (serviceLib.mkOpenWrtDaemon {
      name = "extra-variables-collision";
      start = 63;
      command = "/bin/true";
      extraVariables.DEPENDS_ON = "invalid";
    }).name;
    assert toString dependencyLauncher.thin != toString thinChangedLauncher.thin;
    pkgs.runCommand "service-depends-on" { } ''
      if grep -F 'DEPENDS_ON=' ${noDependencyService.service}; then
        echo "empty dependsOn rendered a dependency line" >&2
        exit 1
      fi
      grep -Fx 'DEPENDS_ON="${fakeThin} ${fakeHost}"' ${orderedDependencyService.service}
      grep -Fx 'DEPENDS_ON="${launcher} ${wasmHost} ${bmcSystemConfig}"' ${productionDependencyService.service}
      test '${dependencyLauncher}' != '${thinChangedLauncher}'
      ! cmp -s ${dependencyService.service} ${hostChangedService.service}
      ! cmp -s ${dependencyService.service} ${thinChangedService.service}
      touch $out
    '';

  wasm-protocol-major =
    assert launcher.protocolMajor == 0;
    assert rejects (parseProtocolMajor "pub const PROTOCOL_VERSION:(u16, u16, u16) = (0, 2, 0);");
    assert rejects
      (parseProtocolMajor ''
        pub const PROTOCOL_VERSION: (u16, u16, u16) = (0, 2, 0);
        pub const PROTOCOL_VERSION: (u16, u16, u16) = (1, 0, 0);
      '');
    pkgs.runCommand "wasm-protocol-major" { } ''
      touch $out
    '';

  wasm-launcher =
    assert launcher.launcherName == "bmc-wasm-thin-v${toString launcher.protocolMajor}";
    pkgs.runCommand "wasm-launcher" { } ''
      script=${launcher}/bin/${launcher.launcherName}
      test -x "$script"
      grep -F '#!/bin/sh' "$script"
      grep -F 'exec ${launcher.thin}/bin/bmc-wasm-thin "$@"' "$script"
      touch $out
    '';

  wasm-wrapper-profile =
    assert profileWrapper.wrapperMode == "profile";
    pkgs.runCommand "wasm-wrapper-profile" { } ''
      script=${profileWrapper}/lib/bmc-widgets/${profileWrapper.name}/bin/${profileWrapper.name}
      grep -F '/run/current-profile/bin/${launcher.launcherName}' "$script"
      grep -F '"$@"' "$script"
      grep -F -e '--wasm "''${0%/*}/../lib/wasm/${profileWrapper.name}.wasm"' "$script"
      if grep -F '${launcher.thin}' "$script" || grep -F '${wasmHost}' "$script" || grep -F '${profileWrapper}' "$script"; then
        echo "profile wrapper contains a baked store path" >&2
        exit 1
      fi
      touch $out
    '';

  wasm-wrapper-baked =
    assert builtins.all (mode: mode == "baked") wasmWrapperTestPackages.bakedModes;
    assert bakedWrapper.wrapperMode == "baked";
    pkgs.runCommand "wasm-wrapper-baked" { } ''
      test -x ${bakedHost}/bin/bmc-wasm-host
      script=${bakedWrapper}/lib/bmc-widgets/${bakedWrapper.name}/bin/${bakedWrapper.name}
      grep -F '${launcher.thin}/bin/bmc-wasm-thin' "$script"
      grep -F '"$@"' "$script"
      if grep -F '/run/current-profile/bin/${launcher.launcherName}' "$script"; then
        echo "baked wrapper contains the profile launcher" >&2
        exit 1
      fi
      touch $out
    '';

  public-widget-assets =
    assert builtins.readFileType publicJpg == "regular";
    assert publicJpg == publicJpeg;
    assert rejects (publicAsset.mkPublicIcon publicAssetManifest "/icon.jpg");
    assert rejects (publicAsset.mkPublicIcon publicAssetManifest "../icon.jpg");
    assert rejects (publicAsset.mkPublicIcon publicAssetManifest "./icon.jpg");
    assert rejects (publicAsset.mkPublicIcon publicAssetManifest "nested//icon.jpg");
    assert rejects (publicAsset.mkPublicIcon publicAssetManifest "icon.exe");
    assert rejects (publicAsset.mkPublicIcon publicAssetManifest "missing.svg");
    assert rejects (publicAsset.mkPublicIcon publicAssetManifest "icon-link.jpg");
    let icon = deckPackages.widget-clock.metadata.assets.icon;
    in
    assert builtins.readFileType icon == "regular";
    assert !(lib.hasInfix "/lib/bmc-widgets/" (toString icon));
    pkgs.runCommand "public-widget-assets" { } ''
      touch $out
    '';

  cargo-deny = profiles.fast.mkCargoDeny {
    config = ../deny.toml;
    checks = [ "bans" "sources" ];
  };

  proto-bindings = pkgs.callPackage ./proto-bindings.nix {
    inherit protoPlugins frontendNodeModules;
    nodejs = pkgs.nodejsFrontend;
  };

  intl-cldr-data = pkgs.callPackage ./intl/cldr-data.nix { inherit intl-cldr-blob intl-tools cldr-json; };

  cargo-deny-wasm = profiles.wasm-widgets-debug.mkCargoDeny {
    config = ../deny-wasm.toml;
    checks = [ "bans" "sources" ];
  };

  cargo-deny-wasm-examples = profiles.wasm-examples-debug.mkCargoDeny {
    config = ../deny-wasm.toml;
    checks = [ "bans" "sources" ];
  };

  gallery-lints = pkgs.runCommand "gallery-lints"
    {
      nativeBuildInputs = [ pkgs.python3 ];
      src = lib.fileset.toSource {
        root = ../.;
        fileset = lib.fileset.unions (
          map (path: ../. + "/${path}") profiles.gallery.clippy.srcFiles
          ++ [ ../scripts/check_gallery_lints.py ]
        );
      };
    } ''
    cd $src
    python3 scripts/check_gallery_lints.py
    touch $out
  '';

  # The gallery never ships to the device and has its own dependency graph,
  # so the device workspace's multiple-version bans and skip list do not apply.
  gallery-deny = profiles.gallery.mkCargoDeny {
    config = ../deny.toml;
    checks = [ "sources" ];
  };

  # `-zstack-size` leaves no trace outside the linked module, so the only
  # honest confirmation is to read the reservation back off every shipped
  # widget. Guards the cargo-side copies of the size in the same pass.
  wasm-stack-size =
    assert lib.assertMsg
      (configuredStackSize wasmStackConfig == wasmStackSize)
      "cargo config disagrees with workspace.nix on the wasm stack size (${toString wasmStackSize})";
    assert lib.assertMsg
      (!(builtins.pathExists widgetsCargoConfig)
        || configuredStackSize widgetsCargoConfig == null)
      "the widget cargo config must not override the repository wasm rustflags";
    assert lib.assertMsg
      (!(builtins.pathExists examplesCargoConfig)
        || configuredStackSize examplesCargoConfig == null)
      "the examples cargo config must not override the repository wasm rustflags";
    pkgs.runCommand "wasm-stack-size" { nativeBuildInputs = [ pkgs.python3 ]; } ''
      python3 ${../bmc-wasm-runtime/tools/wasm_stack.py} \
        --expect ${toString wasmStackSize} \
        ${wasmWidgetsBundle}/*.wasm ${wasmExamples}/*.wasm
      touch $out
    '';

  docs-wasm = profiles.wasm-widgets-debug.mkCargoDoc {
    package = "bmc-wasm-sdk";
  };

  build-wasm-widgets = profiles.wasm-widgets-debug.build;

  clippy-wasm-widgets = profiles.wasm-widgets-debug.clippy.overrideAttrs (old: {
    buildPhase = builtins.replaceStrings [ " --all-targets" ] [ " --all-targets --target wasm32-unknown-unknown" ] old.buildPhase;
  });

  # The wasm32 side of the SDK and of Forge UI, linted from the root workspace:
  # the widget workspace builds the SDK only as a dependency, which clippy does not lint,
  # and no widget depends on Forge UI.
  clippy-wasm-sdk = profiles.ci.clippy.overrideAttrs (old: {
    buildPhase =
      let
        rewritten = builtins.replaceStrings
          [ "--workspace --keep-going --all-features --all-targets" ]
          [ "--package bmc-wasm-sdk --package bmc-forge-ui --target wasm32-unknown-unknown --keep-going --all-features --all-targets" ]
          old.buildPhase;
      in
      assert lib.assertMsg (rewritten != old.buildPhase)
        "clippy-wasm-sdk: nix-lib's clippy no longer passes --workspace --keep-going --all-features --all-targets";
      rewritten;
  });

  # Widget unit tests, run on wasm32 under the wasm test runner.
  # The variable outranks the root cargo config's runner, a script the sandbox does not hold.
  test-wasm-widgets = profiles.wasm-widgets-debug.nextest.overrideAttrs (_: {
    CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER = "${wasm-test-runner}/bin/wasm-test";
  });

  # The SDK's `#[wasm_test]`s, built in the widget workspace
  # that depends on it: the root workspace has no wasm32 profile.
  test-wasm-sdk = profiles.wasm-widgets-debug.nextest.overrideAttrs (old: {
    CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER = "${wasm-test-runner}/bin/wasm-test";
    checkPhase =
      let
        rewritten = builtins.replaceStrings
          [ "--workspace --hide-progress-bar" ]
          [ "--package bmc-wasm-sdk --hide-progress-bar" ]
          old.checkPhase;
      in
      assert lib.assertMsg (rewritten != old.checkPhase)
        "test-wasm-sdk: nix-lib's nextest no longer passes --workspace";
      rewritten;
  });

  # Every first-party source file must carry the GPL license header.
  # The script's exclusion list mirrors docs/devel/license-headers.md.
  license-headers = pkgs.runCommand "license-headers"
    {
      src = lib.fileset.toSource {
        root = ../.;
        fileset = lib.fileset.unions [
          ../scripts/check_license_headers.sh
          ../scripts/license_header_extensions.txt
          (lib.fileset.fileFilter
            (f: builtins.any f.hasExt licenseHeaderExtensions)
            ../.)
        ];
      };
    } ''
    bash $src/scripts/check_license_headers.sh
    touch $out
  '';

  # Deliberately no pipeline job of its own — see tools/test_textures.py for why.
  # Kept as a check so the suite has one reproducible run without a local venv.
  iss-texture-tools = pkgs.runCommand "iss-texture-tools"
    {
      nativeBuildInputs = [
        (pkgs.python3.withPackages (ps: [ ps.pytest ps.pillow ps.numpy ps.tyro ]))
      ];
      src = lib.fileset.toSource {
        root = ../.;
        fileset = lib.fileset.difference
          (lib.fileset.unions [
            (lib.fileset.fileFilter (f: f.hasExt "py") ../widgets-wasm/iss-position/tools)
            ../widgets-wasm/iss-position/tools/pyproject.toml
            ../widgets-wasm/iss-position/src/render/texture.jpg
          ])
          # kept out so nothing here can import cartopy,
          # which this check's python deliberately lacks
          ../widgets-wasm/iss-position/tools/texture_render.py;
      };
    } ''
    cp -r $src/widgets-wasm/iss-position widget
    chmod -R +w widget
    cd widget/tools
    pytest -q
    touch $out
  '';

  python-lint = pkgs.runCommand "python-lint"
    {
      nativeBuildInputs = [ pkgs.ruff pkgs.basedpyright pkgs.python3 ];
      src = lib.fileset.toSource {
        root = ../.;
        fileset = lib.fileset.difference
          (lib.fileset.unions [
            (lib.fileset.fileFilter (f: f.hasExt "py") ../.)
            ../ruff.toml
            ../pyproject.toml
          ])
          # subprojects with their own nix dev shell, deps, and lint setup
          (lib.fileset.unions [
            ../widgets-wasm
            ../widgets-wasm-examples
            ../bmc-virt/harness
            ../bmc-tui
            ../web-probe
            ../bmc-intl/sweep
          ]);
      };
    } ''
    # Writable, so the workspace venv can be linked into it below.
    cp -r $src src
    chmod -R +w src
    cd src

    export RUFF_CACHE_DIR="$(mktemp -d)"
    ruff check

    # The uv workspace's own environment, so imports resolve to the versions `uv.lock` pins.
    # Linked where the config's `venv` points: basedpyright exits 3 on a configured venv
    # it cannot find, even with `--pythonpath` given.
    ln -s ${python-lint-venv} .venv
    basedpyright
    touch $out
  '';

  # Resolved entries must match what the index publishes;
  # widget-hello-widget keeps that checked even when the shipped list is empty.
  widget-autoinstall =
    let
      autoinstall = deckPackages.core.pkg.widgetAutoinstall;
      fromEntry = p: p.version == deckPackages.${p.name}.version
        && p.storePath == "${deckPackages.${p.name}.pkg}"
        && builtins.hasContext p.storePath;
    in
    assert rejects (autoinstall.resolve [ "widget-does-not-exist" ]);
    assert rejects (autoinstall.resolve [ "core" ]);
    assert lib.all fromEntry (autoinstall.resolve [ "widget-hello-widget" ]);
    assert lib.all fromEntry autoinstall.autoInstall;
    pkgs.runCommand "widget-autoinstall" { } ''
      test -e ${autoinstall.tests.scripts}
      test -e ${autoinstall.tests.layout}
      test -e ${deckPackages.core.pkg.tests.widget-autoinstall-join}
      touch $out
    '';

  factory-copy-activation = pkgs.runCommand "factory-copy-activation" { } ''
    test -e ${deckPackages.core.pkg.tests.factory-copy-activation}
    test -e ${deckPackages.core.pkg.tests.activation-layout}
    touch $out
  '';

  # A stamp must reach the file and the metadata while every path core links
  # to stays the same: the device then restarts nothing for a version bump.
  core-version-stamp =
    let
      core = deckPackages.core;
      stamped = core.override { bmcVersion = "2026.09.18-39e9db98-26.10"; };
      otherStamp = core.override { bmcVersion = "2026.09.18-39e9db98"; };
      bare = core.override { bmcVersion = null; };
      defaultStamp = core.metadata.bmc_version or null;
      defaultShape = "[0-9]{4}\\.[0-9]{2}\\.[0-9]{2}-[0-9a-f]{8}-dev(-dirty)?";
    in
    assert defaultStamp == null || builtins.match defaultShape defaultStamp != null;
    assert (lib.functionArgs core.override) ? bmcVersion;
    assert stamped.metadata == { bmc_version = "2026.09.18-39e9db98-26.10"; };
    assert !(bare ? metadata);
    assert stamped.pkg.unstamped.drvPath == bare.pkg.unstamped.drvPath;
    assert otherStamp.pkg.unstamped.drvPath == bare.pkg.unstamped.drvPath;
    assert rejects (core.override { bmcVersion = ""; }).pkg.drvPath;
    assert rejects (core.override { bmcVersion = " \n"; }).pkg.drvPath;
    pkgs.runCommand "core-version-stamp" { } ''
      test "$(cat ${stamped.pkg}/special/copy/etc/bmc_version)" = 2026.09.18-39e9db98-26.10
      test ! -e ${bare.pkg}/special/copy/etc/bmc_version
      touch $out
    '';

  # The init index must describe the core the tarball installs; a stale
  # bosVersion stamp there would show the firmware as the packages version.
  init-artifacts-version =
    let
      stamp = "2026.09.18-39e9db98-26.10";
      stamped = (mkInitArtifacts { bmcVersion = stamp; }).init-index-armv7;
      plain = (mkInitArtifacts { }).init-index-armv7;
      stampedCore = (deckPackages.core.override { bmcVersion = stamp; }).pkg;
      defaultStamp = deckPackages.core.metadata.bmc_version or "none";
    in
    pkgs.runCommand "init-artifacts-version" { nativeBuildInputs = [ pkgs.jq ]; } ''
      core() { jq -ce '.packages[] | select(.name == "core")' "$1/nix-package-index.v1.json"; }
      test "$(core ${stamped} | jq -r .metadata.bmc_version)" = '${stamp}'
      test "$(core ${stamped} | jq -r .store_path)" = '${stampedCore}'
      test "$(core ${plain} | jq -r '.metadata.bmc_version // "none"')" = '${defaultStamp}'
      touch $out
    '';
}
