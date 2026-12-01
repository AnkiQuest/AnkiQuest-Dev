# ankiquest-ci: the CI checks and downloads AnkiQuest repositories
# share. Building it runs its tests.
{
  git,
  lib,
  rustPlatform,
}:
rustPlatform.buildRustPackage {
  pname = "ankiquest-ci";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  # A test searches a repository it makes.
  nativeCheckInputs = [git];

  meta = {
    description = "The CI checks and downloads AnkiQuest repositories share";
    license = lib.licenses.agpl3Plus;
    mainProgram = "ankiquest-ci";
  };
}
