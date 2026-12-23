use rune::gpu::builtin_spv::{AlignedSpv, BuiltinSpvEntry, register_builtin_spv_library};

static WINDFOIL: &AlignedSpv<[u8]> = &AlignedSpv(*include_bytes!("../../assets/rune/windfoil.spv"));
static GLYPH: &AlignedSpv<[u8]> = &AlignedSpv(*include_bytes!("../../assets/rune/glyph.spv"));

const fn entry(key: &'static str, archive: &AlignedSpv<[u8]>) -> BuiltinSpvEntry {
    BuiltinSpvEntry {
        key,
        word_offset: 0,
        word_len: (archive.as_bytes().len() / 4) as u32,
    }
}

// Rune resolves WGSL source hashes in registration order. Install just the two
// startup pipelines before the renderer registers its full Vulkan archive.
pub(crate) fn register() {
    static MAIN: [BuiltinSpvEntry; 1] = [entry("d55d28a918db7a1555c89e6b671c5284", WINDFOIL)];
    static FILL: [BuiltinSpvEntry; 1] = [entry("3a93940b6f5f2dc889caf3fc4935f3b5", GLYPH)];
    register_builtin_spv_library(WINDFOIL, &MAIN);
    register_builtin_spv_library(GLYPH, &FILL);
}

#[cfg(test)]
mod tests {
    use rune::gpu::builtin_spv::{lookup_builtin_spv_key, register_uber_spv_library};

    #[test]
    fn optimized_shaders_take_precedence_over_runes_uber_archive() {
        super::register();
        register_uber_spv_library();
        for (key, expected) in [
            ("d55d28a918db7a1555c89e6b671c5284", super::WINDFOIL),
            ("3a93940b6f5f2dc889caf3fc4935f3b5", super::GLYPH),
        ] {
            let words = lookup_builtin_spv_key(key).unwrap();
            assert!(std::ptr::eq(words, expected.as_words()), "{key}");
        }
    }
}
