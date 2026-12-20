{
  lib,
  callPackage,
  rustPlatform,
  makeWrapper,
  patchelf,
}:
let
  deps = callPackage ./deps.nix { };
  workspaceVersion = (lib.importTOML ../Cargo.toml).workspace.package.version;
in
rustPlatform.buildRustPackage {
  pname = "sims4-mod-manager";
  version = workspaceVersion;

  src = lib.cleanSource ../.;

  cargoLock = {
    lockFile = ../Cargo.lock;
    # For jonny-rust-ui, which comes from git.
    allowBuiltinFetchGit = true;
  };

  cargoBuildFlags = [ "-p" "sims4-mod-manager" ];

  nativeBuildInputs = deps.nativeBuildInputs ++ [
    makeWrapper
    patchelf
  ];
  buildInputs = deps.buildInputs;

  dontUseCmakeConfigure = true;

  dontCargoUseSystemLibs = true;

  doCheck = false;

  postInstall = ''
    install -Dm644 crates/app/assets/desktop/sims4-mod-manager.desktop \
      $out/share/applications/sims4-mod-manager.desktop
    install -Dm644 crates/app/assets/desktop/sims4-mod-manager.svg \
      $out/share/icons/hicolor/scalable/apps/sims4-mod-manager.svg
  '';

  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath deps.runtimeLibs} $out/bin/sims4-mod-manager
    wrapProgram $out/bin/sims4-mod-manager \
      --prefix PATH : ${lib.makeBinPath deps.runtimeTools}
  '';

  passthru = { inherit deps; };

  meta = {
    description = "Install and manage The Sims 4 mods";
    homepage = "https://github.com/JonnyBro/sims4-mod-manager";
    license = lib.licenses.gpl3Plus;
    mainProgram = "sims4-mod-manager";
    platforms = [ "x86_64-linux" "aarch64-linux" ];
  };
}
