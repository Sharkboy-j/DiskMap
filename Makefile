RUST_BIN := $(shell dirname "$$(rustup which cargo 2>/dev/null || command -v cargo)")
export PATH := $(RUST_BIN):$(PATH)
TARGET := aarch64-apple-darwin
APP := build/DiskMap.app
CONTENTS := $(APP)/Contents
ICONS := build/DiskMap.iconset

.PHONY: app lint sparkle

app: DiskMap.png sparkle
	cargo build --target $(TARGET) --release --locked -j 6
	mkdir -p $(CONTENTS)/MacOS $(CONTENTS)/Resources $(ICONS)
	cp -R locales/*.lproj $(CONTENTS)/Resources/
	cp Info.plist $(CONTENTS)/Info.plist
	strip -x -o $(CONTENTS)/MacOS/DiskMap target/$(TARGET)/release/diskmap
	@set -e; for side in 16 32 128 256 512; do \
		sips -z $$side $$side DiskMap.png --out $(ICONS)/icon_$${side}x$$side.png >/dev/null; \
		sips -z $$((side*2)) $$((side*2)) DiskMap.png --out $(ICONS)/icon_$${side}x$$side@2x.png >/dev/null; \
	done
	iconutil -c icns $(ICONS) -o $(CONTENTS)/Resources/DiskMap.icns
	ditto build/sparkle/Sparkle.framework $(CONTENTS)/Frameworks/Sparkle.framework
	cp build/sparkle/LICENSE $(CONTENTS)/Resources/Sparkle-LICENSE
	plutil -insert SUPublicEDKey -string "$$(cat Sparkle.pub)" $(CONTENTS)/Info.plist
	if [ -n "$$RELEASE_VERSION" ]; then \
		plutil -replace CFBundleShortVersionString -string "$$RELEASE_VERSION" $(CONTENTS)/Info.plist && \
		plutil -replace CFBundleVersion -string "$$RELEASE_VERSION" $(CONTENTS)/Info.plist; \
	fi
	bash scripts/sign.sh
	lipo $(CONTENTS)/MacOS/DiskMap -verify_arch arm64
	lipo $(CONTENTS)/Frameworks/Sparkle.framework/Sparkle -verify_arch arm64

sparkle:
	bash scripts/sparkle.sh

DiskMap.png: DiskMap.svg
	sips -s format png $< --out $@

lint:
	plutil -lint Info.plist locales/*.lproj/InfoPlist.strings
	cargo fmt --check
	cargo clippy --target $(TARGET) --locked -- -D warnings
