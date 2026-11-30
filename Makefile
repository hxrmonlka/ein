CARGO ?= cargo

.DEFAULT_GOAL := build
.PHONY: build fmt fmt-check check lint test clean

build:
	$(CARGO) build

fmt:
	$(CARGO) fmt --all

fmt-check:
	$(CARGO) fmt --all -- --check

check:
	$(CARGO) check --all-targets

lint:
	$(CARGO) clippy --all-targets -- -D warnings

test: fmt-check lint
	$(CARGO) test

clean:
	$(CARGO) clean
