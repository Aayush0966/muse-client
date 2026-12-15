# Media and files

Pictures from the web load only after a click. Video and audio play only from files Muse made; a web one opens as a tab. Files Muse made are `sandbox://…` paths and load directly.

- `gallery` — `images:[{"src":"sandbox://work/a.png","caption":"…","alt":"…"}]`, `cols`, `ratio` square|wide|natural. Click to enlarge.
- `imgcompare` — `before`, `after`, `labels`. A reveal slider.
- `zoom` — `src`, `alt`, `max`. Pan and zoom one picture.
- `video`, `audio` — `src`, `title`. Pause when scrolled away.
- `file` — `path` (a sandbox file), `name`, `note`. Opens in the chat's viewer. `pdf` — same, for a PDF.
- `link` — `url` (http or https only), `title`, `note`. Opens as a tab.

Sources allowed: `sandbox://`, `https://` / `http://` links, and small embedded `data:image/png|jpeg|gif|webp;base64,…` pictures. Anything else is refused.
