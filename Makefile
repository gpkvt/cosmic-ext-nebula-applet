APP_NAME := cosmic-ext-nebula-applet
APP_ID := com.gpkvt.CosmicNebulaApplet
PREFIX ?= /usr/local
BINDIR ?= $(PREFIX)/bin
DATADIR ?= $(if $(filter /usr/local,$(PREFIX)),/usr/share,$(PREFIX)/share)
DESTDIR ?=
SUDO ?= sudo
PYTHON ?= python3
RESTART ?= 1

.PHONY: build check install install-files restart uninstall
build:
	cargo build --release --locked

check:
	$(PYTHON) -m unittest discover -s tests -p 'test_restart_applet.py'
	cargo test --workspace --all-targets --locked
	cargo check --workspace --all-targets --locked

install: build
	$(if $(DESTDIR),,$(SUDO)) $(MAKE) install-files PREFIX="$(PREFIX)" BINDIR="$(BINDIR)" DATADIR="$(DATADIR)" DESTDIR="$(DESTDIR)"
ifeq ($(strip $(DESTDIR)),)
ifeq ($(RESTART),1)
	$(PYTHON) scripts/restart-applet.py "$(BINDIR)/$(APP_NAME)"
endif
endif

restart:
ifeq ($(strip $(DESTDIR)),)
	$(PYTHON) scripts/restart-applet.py "$(BINDIR)/$(APP_NAME)"
else
	@echo "Skipping applet restart for staged installation."
endif

install-files:
	install -Dm0755 target/release/$(APP_NAME) "$(DESTDIR)$(BINDIR)/$(APP_NAME)"
	install -Dm0644 data/$(APP_ID).desktop "$(DESTDIR)$(DATADIR)/applications/$(APP_ID).desktop"
	install -Dm0644 data/$(APP_ID).svg "$(DESTDIR)$(DATADIR)/icons/hicolor/scalable/apps/$(APP_ID).svg"

uninstall:
	$(if $(DESTDIR),,$(SUDO)) rm -f "$(DESTDIR)$(BINDIR)/$(APP_NAME)" "$(DESTDIR)$(DATADIR)/applications/$(APP_ID).desktop" "$(DESTDIR)$(DATADIR)/icons/hicolor/scalable/apps/$(APP_ID).svg"

