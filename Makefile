# The checks of the repository. Run them inside `nix develop`, which provides the toolchain.
CARGO ?= cargo

.PHONY: check fmt lint test test-min long msrv mutants

# the gate of every change
check: fmt lint test test-min

fmt:
	$(CARGO) fmt --check

lint:
	$(CARGO) clippy --workspace --all-targets -- -D warnings

test:
	$(CARGO) test --workspace

# without the default features: no macros, no signal handling, no dependency
test-min:
	$(CARGO) build --no-default-features
	$(CARGO) test --no-default-features --lib --tests

# the tests of sheer size, which the default run leaves out
long:
	$(CARGO) test --release -- --ignored

# the tests on the minimum supported Rust version, in a build directory of their own
msrv:
	nix develop .#msrv -c env CARGO_TARGET_DIR=target/msrv cargo test --workspace

# every listed change to the library must fail a test
mutants:
	python3 tools/mutants/run.py
