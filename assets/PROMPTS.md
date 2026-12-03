# Telar temporary identity

Generated with the built-in image generation tool. Visual direction: full dark monochrome, `#0b0a10` background, warm white and charcoal; no neon or bright colors.

## Logo — `logo.png`

Use case: logo-brand. Create one temporary macOS app icon for Telar, an AI-first terminal organizing coding agents and terminal workspaces. Square 1024x1024, full dark monochrome, near-black #0b0a10 background with subtle charcoal rounded-square inset tile. Center a single beautifully simple off-white geometric mark combining a terminal prompt chevron and three interwoven horizontal threads, evoking a loom (telar). Bold recognizable silhouette legible at 32px. Flat vector-like precision, premium developer-tool aesthetic, restrained very subtle shadow, no colorful glow, no gradients of color, no mockup, no text, no letters, no watermark. Output only the icon artwork.

## Banner — `banner.png`

Use case: ads-marketing. Create exactly one wide GitHub README banner for the developer terminal app Telar. Use the previous image as brand identity reference: same white terminal chevron with interwoven threads mark. Wide 3:1 landscape composition. Full dark monochrome, background #0b0a10, extremely subtle charcoal woven thread lines in far right background, no bright colors or neon. Small reference brand mark on left of a beautifully typeset large off-white word 'Telar' in clean modern sans serif, centered together in generous negative space. Beneath in smaller light gray type exact text 'A terminal for your coding agents'. Small subdued pill below exact text 'IN DEVELOPMENT'. Refined minimal editorial developer tool identity, flat artwork, no device mockups, no screenshots, no extra text, no watermarks.

Final banner edit prompt: Replace only the status pill text with "IN DEVELOPMENT"; preserve the existing logo, wordmark, tagline, dark palette, layout, and dimensions.

## Pure-black banner revision

Built-in image generation edit of `assets/banner.png`: change the background to solid `#000000`; remove charcoal/purple tint, noise, vignettes and gray gradient fills. Preserve wide 3:1 composition, woven-terminal logo, white “Telar” wordmark, exact English tagline “A terminal for your coding agents” and “IN DEVELOPMENT”. Use white tagline text, a subtle outlined glass status pill without opaque gray fill, and barely visible translucent glass thread curves on the right. No new text, colors or layout changes.


## Official SVG logo revision

The source of truth is now the user-supplied `logo.svg`, not the earlier AI-generated woven-chevron mark. Icon PNG/ICNS exports are rendered deterministically from the original vector paths using `scripts/generate-icon.sh`; the icon itself is not AI-generated.

Banner edit used the built-in image tool with two references: the existing banner as edit target, and the official rendered icon as the authoritative identity reference. Prompt: Replace only the old chevron/woven-thread mark with the exact white two ascending S-joined ribbon shapes from the new reference, without its app tile. Preserve the wide 3:1 composition, pure `#000` background, white Telar wordmark, exact English tagline “A terminal for your coding agents”, exact “IN DEVELOPMENT” glass-outline pill, and faint right-side thread curves. No logo reinterpretation, chevron, neon, gray background or extra text.
