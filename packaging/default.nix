{
  pkgs,
  rust,
  desktop,
  fonts,
}:
let
  platform = pkgs.makeRustPlatform {
    cargo = rust;
    rustc = rust;
  };
  manifest = builtins.fromTOML (builtins.readFile ../Cargo.toml);
in
platform.buildRustPackage {
  pname = "helm-desktop";
  inherit (manifest.workspace.package) version;
  src = pkgs.lib.fileset.toSource {
    root = ../.;
    fileset = pkgs.lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
      ../LICENSE
      ./helm.desktop
      ./helm.svg
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = with pkgs; [
    pkg-config
    clang
    makeWrapper
    git
    desktop-file-utils
  ];
  buildInputs =
    desktop
    ++ (with pkgs; [
      openssl
      zlib
      sqlite
      libgit2
      libsecret
    ]);
  LIBCLANG_PATH = "${pkgs.lib.getLib pkgs.llvmPackages.libclang}/lib";
  cargoBuildFlags = [
    "-p"
    "helm-desktop"
  ];
  cargoTestFlags = [ "--workspace" ];
  preCheck = ''
    export HOME="$TMPDIR/helm-test"
    mkdir -p "$HOME"
  '';
  postInstall = ''
    wrapProgram "$out/bin/helm-desktop" \
      --suffix PATH : "${pkgs.lib.makeBinPath [ pkgs.git ]}" \
      --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath desktop}" \
      --set HELM_SPELL_DICT_DIR "${pkgs.hunspellDicts.en_US}/share/hunspell" \
      --set-default FONTCONFIG_FILE "${fonts}"
    desktop-file-validate packaging/helm.desktop
    install -Dm644 packaging/helm.desktop "$out/share/applications/helm.desktop"
    install -Dm644 packaging/helm.svg "$out/share/icons/hicolor/scalable/apps/helm.svg"
    install -Dm644 LICENSE "$out/share/licenses/helm-desktop/LICENSE"
  '';
  meta = {
    description = "Native Linux workspace for Codex and OpenCode";
    mainProgram = "helm-desktop";
    license = pkgs.lib.licenses.mit;
    platforms = [ "x86_64-linux" ];
  };
}
