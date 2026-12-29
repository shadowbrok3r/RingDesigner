# Customer studios

Run `crates/ringdesign-desk/install-previews.sh --tailscale` from the repository root to rebuild the two private previews. Omit the flag to skip configuring Tailscale Serve. The installer leaves the existing `ring-designer` service and its orders alone.

| Site | Page | Local page port | Local staff port | Quote directory |
| --- | --- | --- | --- | --- |
| Kings of Alchemy | `/ring-studio/` | 8943 | 8944 | `~/.local/share/ring-studio/quotes` |
| Jeweler Studio | `/jeweler-studio/` | 8945 | 8946 | `~/.local/share/jeweler-studio/quotes` |

The desk selects `QUOTE_DESK_SHOP=kings` by default and rejects cathedral, solitaire and stone-row requests. Use `jeweler` on a separate instance to enable those designs. Keep each staff port on loopback. Each preview stores test requests on disk, so use sample contact details.

## Product links

Pass the shop's crest ID in the query string, for example `/ring-studio/?crest=takeda-bishi`. This opens a round signet. A shared design fragment takes precedence over the product selection. Use **Copy link** to capture a particular size, metal, finish and engraving. A link includes the inscription, so share it only with people who should see those words.

The catalog in `../ringdesign-order/src/crests.rs` ties each ID to an engraved SVG. Advance the artwork revision when changing a motif. For an existing quote, use the archived `design.ring.json` to recover its exact artwork.

## Customer artwork

Open `/ring-studio/?view=artwork` for the uploader or `/ring-studio/?view=sample` for a practice seal. In Jeweler Studio, choose a signet and open **Face → Upload**. Use PNG, JPEG, WebP or a simple path-based SVG under 8 MB. Export text and complex vectors as a high-contrast PNG. The browser trims the border and converts selected ink to a 384 by 384 binary mask. Adjust contrast or invert before saving.

**Move art** switches to a top projection. Drag on the ring, nudge with the arrow keys, or adjust the two position sliders. A circular working area keeps the mark inside the signet rim, including on a shield or heart. At 100% the artwork must stay centered. Positive offsets run right and down in this view. Rotation is clockwise. The depth range is 0.15 to 0.35 mm.

**Designs → Save this design** keeps the mask and editable placement in this browser. It does not keep the original source tones, so reimport the file to redo thresholding after reopening. **Save proof** downloads a PNG with two views and the design reference. Private artwork is excluded from shared URLs. The source file and its name stay on the device.

**Review engraving** requires confirmation of permission and approval of the placement. Submitting sends the mask, placement, ring choices, proof ID and contact fields to the matching desk. The desk checks the ID against those choices, records both confirmations with its receipt time, and checks again before building. Use the reference on the casting sheet to match the proof. The archived design embeds the placed engraving as a 16-bit image.

## Workshop revisions

Open `/ring-studio/workshop.html` or `/jeweler-studio/workshop.html` on the preview host. Each workshop lists only its own artwork requests. The installer sets `QUOTE_DESK_WORKSHOP_HOST` and `QUOTE_DESK_WORKSHOP_LOGIN` from the machine owner's Tailscale account with `--tailscale`. Remote access depends on [Serve's identity headers](https://tailscale.com/docs/features/tailscale-serve#identity-headers). Keep these services on loopback behind Serve. For a local session open `http://127.0.0.1:8943/ring-studio/workshop.html` or the corresponding jeweler page on 8945.

1. Open a quote by reference. **Pen** and **Erase** retouch the submitted mask. **Widen** brushes a chosen edge adjustment onto only the strokes under the pointer. Each pass adds the selected distance on each exposed edge, once per drag. **Thicken all** and **Thin all** apply to the whole mark. Check **Changes** for lost gaps and new ink, then inspect the 3D cut. Placement, depth and ring choices stay fixed.
2. **Save draft** keeps the working copy private. Under **Review & share**, add a note and choose **Create private link** once the current proof renders. Copy it before leaving, or use the device's Share menu. Only a digest of the secret is saved. **Renew link** replaces a lost or expired link. **Revoke link** disables a pending link.
3. A link works for seven days for anyone with access to the preview and the complete link. Share it only with the intended reviewer. The comparison includes the original submission, the proposed revision and the workshop note. It omits contact details. Dragging or zooming moves both rings. The recipient can approve that proof or request changes. No email is sent automatically.
4. **Check status** updates feedback and the file links. Saving a draft leaves a pending review open. Publishing another revision invalidates the previous link. The new version reaches bench files only after approval. Each quote keeps its initial files, a private `workshop.json` history and separate `revision-N/` directories for approved builds.

## Bench review

The quote builder evaluates lost wax. Review the casting sheet for fine strokes and use a separate sand assessment before making a two-part mould. The private comparison prices are provisional. After reviewing the build, enter the agreed USD price in the staff inbox to download Shopify draft variables. The download does not create a Shopify order or email the customer.
