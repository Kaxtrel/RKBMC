# Development

Use issues and pull requests in https://github.com/Kaxtrel/rustkvm against `main`.
Include the problem, intended behavior and validation. Follow [AGENTS.md](AGENTS.md)
for code conventions and [docs/testing.md](docs/testing.md) for checks.

Cross-compile device builds for `aarch64-unknown-linux-gnu`. Build the frontend
before the backend because frontend assets are embedded in the device executable.
Do not commit runtime configuration, credentials, model binaries or test captures.
