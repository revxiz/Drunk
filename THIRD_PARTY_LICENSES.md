# Third-Party Licenses

Drunk is licensed under the GNU General Public License v3.0 (see [LICENSE](LICENSE)).

The runtime built by `runtime/build-runtime.sh` downloads, patches, and compiles the following upstream open-source projects from pinned revisions in [runtime/manifest.env](runtime/manifest.env):

| Component | Upstream Repository | License |
|---|---|---|
| Android Translation Layer (ATL) | https://gitlab.com/android_translation_layer/android_translation_layer | GPL-3.0 |
| wolfSSL | https://github.com/wolfSSL/wolfssl | GPL-3.0 (with FOSS exception) |
| art_standalone (AOSP ART) | https://gitlab.com/android_translation_layer/art_standalone | Apache-2.0 |
| bionic_translation | https://gitlab.com/android_translation_layer/bionic_translation | BSD / Apache-2.0 / GPL (per upstream files) |
| libopensles-standalone | https://gitlab.com/android_translation_layer/libopensles-standalone | Apache-2.0 |
| Google R8 / D8 (build-time tool) | https://r8.googlesource.com/r8 | BSD-3-Clause |
| Khronos Vulkan-Headers (optional build-time fallback) | https://github.com/KhronosGroup/Vulkan-Headers | Apache-2.0 OR MIT |

Rust crate dependencies for the launcher and tools are pinned in [Cargo.lock](Cargo.lock) and carry permissive open-source licenses (MIT, Apache-2.0, BSD, ISC, or Unicode-3.0).

Drunk does not include or redistribute any Roblox software, APKs, or assets.
