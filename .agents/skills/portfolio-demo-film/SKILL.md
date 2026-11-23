---
name: portfolio-demo-film
description: Plan, capture, refine, or deliver a product demonstration film for a portfolio. Covers an intentional product journey, legible motion, looping, and placement-specific delivery; use for demo films rather than general video editing or application performance diagnosis.
---

# Portfolio Demo Film

Make the product's value understandable through an intentional visual journey, then preserve that journey through capture and delivery.

## Choose the treatment

1. Read the current creative brief, existing film, capture tooling, and destination media guidance. Establish the story, target placements, duration, aspect ratios, and requested deliverable: plan, preview, export, or integration. Respect any existing review checkpoints.
2. Choose genuine application capture for demonstrating real workflows; use authored motion when an explanatory or conceptual treatment is requested. A recording request should retain the application's behavior. Distinguish illustrative sequences from actual product output.
3. Specify a short sequence of meaningful actions, readable holds, cursor movement, and opening/closing states. Continuous takes, cuts, and loop length are creative choices from the brief. Match pacing to whether narration exists; avoid long idle waits and unexplained camera movement.

## Capture or compose

- Prefer an authorized local or staging setup with representative seeded data. Warm media and stabilize the intended state before a take. Keep source recordings and reproducible action sequences outside public delivery.
- Use a visible, purposeful cursor when it explains an interaction. Preserve readable text and fine detail at the destination's actual size.
- Inspect a representative segment before an expensive full capture. Diagnose softness or stutter at the source before adjusting delivery encodes. Increasing encoded frame rate does not create genuine captured motion.
- When a seamless loop is requested, match ending and opening application, cursor, camera, and media states; inspect playback across the seam.

## Deliver and verify

Encode each required placement from the best available master. Choose dimensions, frame rate, codec/container, and byte budget from actual rendered size, DPR, motion, browser support, and current hosting constraints. Inspect delivered playback and sharpness; compare quality metrics only under equivalent raster and reference conditions.

Retain existing placements unless integration is requested. Verify changed placements for framing, poster, autoplay policy, reduced motion, and visibility-driven playback as relevant. Separate visual approval from encoding and integration checks; an export finishing successfully is not visual verification.

Return the requested preview or film with a compact variant table and verified limitations. Update the existing capture/media note when implementation changes its recipe. Close only browser sessions and temporary servers created for this task.

## Reuse tooling skills

- For browser capture, use the available `playwright-cli` skill and its video-recording reference, or the project's existing capture harness.
- For an authored Remotion composition, use `remotion-create`; use `remotion-render` when export is requested. Load only the relevant Remotion guidance.
- Follow the available documentation workflow for unfamiliar capture or encoding options. Keep commands and encoding recipes in project tooling rather than duplicating them here.

Discover skills from the current catalog. Browser access follows the session's authorization; this skill grants none by itself. Missing capture tools warrant a clear limitation, not silently substituting a slideshow for an application recording.
