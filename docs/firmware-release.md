# Release packaging

Build application packages with `scripts/devkit.sh run scripts/build-app.sh`.
The package contains the ARM64 executable, checksum and build information in
`out/app/`. For an optional full firmware image, see [building.md](building.md).
The normal Radxa deployment uses the existing Linux system and the Work layout
in [radxa-runtime-layout.md](radxa-runtime-layout.md).

Before publishing binaries, test the exact build on the board, record its checksum
and configuration requirements, and provide the corresponding source and license
information. `scripts/gpl-source-bundle.sh` packages committed application source;
include SDK and dependency source/license material when distributing firmware.
Retain `LICENSE` and applicable copyright and third-party notices in redistributed
source packages.

This repository has no automatic binary, container or firmware publication
workflow. Published tags and assets should describe the actual build and checks;
do not reuse validation claims for another executable.
