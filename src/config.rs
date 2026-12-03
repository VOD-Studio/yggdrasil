//! 启动期一次性加载的进程级配置（Tier B：重启生效）。
#![cfg(any(feature = "server", test))]

use crate::models::settings::{
    ImageLimitSettings, RateLimitSettings, RunnerSettings, SsrCacheSettings, WebpSettings,
};
use std::sync::OnceLock;

macro_rules! tier_b_config {
    ($(($static_name:ident, $setter:ident, $getter:ident, $ty:ty, $label:literal)),* $(,)?) => {
        $(
            static $static_name: OnceLock<$ty> = OnceLock::new();

            #[cfg(feature = "server")]
            pub fn $setter(cfg: $ty) {
                if $static_name.set(cfg).is_err() {
                    tracing::warn!(concat!($label, " config already initialized, ignoring subsequent set"));
                }
            }

            pub fn $getter() -> $ty {
                $static_name.get().cloned().unwrap_or_default()
            }
        )*
    };
}

tier_b_config!(
    (
        RATE_LIMIT_CFG,
        set_rate_limit,
        rate_limit,
        RateLimitSettings,
        "rate_limit"
    ),
    (WEBP_CFG, set_webp, webp, WebpSettings, "webp"),
    (
        IMAGE_LIMIT_CFG,
        set_image_limit,
        image_limit,
        ImageLimitSettings,
        "image_limit"
    ),
    (
        SSR_CACHE_CFG,
        set_ssr_cache,
        ssr_cache,
        SsrCacheSettings,
        "ssr_cache"
    ),
    (RUNNER_CFG, set_runner, runner, RunnerSettings, "runner"),
);

#[cfg(feature = "server")]
pub static MAX_IMAGE_DIMENSION: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
    let val = image_limit().max_dimension;
    tracing::info!("Image dimension limit loaded from DB: {}", val);
    val
});

#[cfg(feature = "server")]
pub static MAX_IMAGE_PIXELS: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
    let val = image_limit().max_pixels.min(u32::MAX as u64) as u32;
    tracing::info!("Image pixel limit loaded from DB: {}", val);
    val
});
