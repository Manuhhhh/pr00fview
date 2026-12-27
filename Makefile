.DEFAULT_GOAL := run
.PHONY: run build check test fmt lint release install appimage ci clean help

COMPILER ?= flint
ifeq ($(COMPILER),flint)
runner := ./flint
target := target/flint
else ifeq ($(COMPILER),cargo)
runner := cargo
target := target
else
$(error COMPILER must be flint or cargo)
endif

# Pass words as data, not shell code. Disable filename expansion for run arguments.
override export ARGS := $(value ARGS)
override export INSTALL_PATH := $(value INSTALL_PATH)
run:
	@set -f; exec $(runner) run --locked -p pr00fview -- $$ARGS

build:
	$(runner) build --locked -p pr00fview

check:
	$(runner) check --locked --workspace

test:
	$(runner) test --locked --workspace

fmt:
	cargo fmt --all

lint:
	$(runner) clippy --workspace --all-targets --locked -- -D warnings

release:
	$(runner) build --locked --release -p pr00fview
	@echo 'Built $(or $(CARGO_TARGET_DIR),$(target))/release/pr00fview'

install: release
	bash ci/install.sh '$(or $(CARGO_TARGET_DIR),$(target))/release/pr00fview'

appimage:
	bash ci/appimage.sh

ci:
	COMPILER=$(COMPILER) bash ci/quality.sh

# Other experiments and benchmark reports may live under target/.
clean:
	$(runner) clean -p pr00fview -p pr00fview-core -p verify-core

help:
	@printf '%s\n' \
	  'make [run]  Build and open Pr00fview (default); e.g. make run ARGS="../bevy"' \
	  'make build  Compile Pr00fview without launching it' \
	  'make check  Check the workspace' \
	  'make test   Run workspace tests' \
	  'make clean  Remove only workspace package artifacts' \
	  'make fmt    Format the workspace with Cargo' \
	  'make lint   Run Clippy with warnings as errors' \
	  'make release  Build the release binary' \
	  'make install  Build and install the release binary; INSTALL_PATH=<file> overrides ~/.local/bin/pr00fview' \
	  'make appimage  Package HEAD as a Linux AppImage (needs Docker)' \
	  'make ci     Run the quality gate' \
	  'make help   Show these commands' \
	  'Use COMPILER=cargo instead of Flint for run, build, check, test, lint, release, install, ci or clean.'
