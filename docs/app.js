(function () {
  const REPO = "nikoladorcol/TinyDAW";
  const RELEASES_URL = `https://github.com/${REPO}/releases`;
  const API_URL = `https://api.github.com/repos/${REPO}/releases?per_page=5`;

  function detectOS() {
    const ua = (navigator.userAgent || "").toLowerCase();
    const plat = (navigator.platform || "").toLowerCase();
    if (ua.includes("mac") || plat.includes("mac")) return "mac";
    if (ua.includes("win") || plat.includes("win")) return "win";
    if (ua.includes("linux") || plat.includes("linux")) return "linux";
    return "unknown";
  }

  function formatMB(bytes) {
    if (!bytes || bytes <= 0) return "";
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  const os = detectOS();
  const osCard = document.getElementById(`dl-card-${os}`);
  if (osCard) {
    osCard.classList.add("dl-card--recommended");
  }

  const heroBtn = document.getElementById("hero-download-btn");
  const heroLbl = document.getElementById("hero-download-label");
  const heroMeta = document.getElementById("hero-release-meta");
  const navVer = document.getElementById("nav-version");
  const showcaseVer = document.getElementById("showcase-version");
  const dlSub = document.getElementById("download-subtitle");

  // Full-resolution screenshot lightbox
  const lightbox = document.getElementById("screenshot-lightbox");
  const triggerBtn = document.getElementById("screenshot-trigger");
  const zoomBtn = document.getElementById("screenshot-zoom-btn");
  const closeBtn = document.getElementById("lightbox-close");

  function openLightbox() {
    if (!lightbox) return;
    lightbox.hidden = false;
    document.body.style.overflow = "hidden";
  }

  function closeLightbox() {
    if (!lightbox || lightbox.hidden) return;
    lightbox.hidden = true;
    document.body.style.overflow = "";
  }

  if (triggerBtn) triggerBtn.addEventListener("click", openLightbox);
  if (zoomBtn) zoomBtn.addEventListener("click", openLightbox);
  if (closeBtn) closeBtn.addEventListener("click", closeLightbox);
  if (lightbox) {
    lightbox.addEventListener("click", (e) => {
      if (e.target === lightbox) closeLightbox();
    });
  }
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeLightbox();
  });

  const dlMac = document.getElementById("dl-mac");
  const dlWin = document.getElementById("dl-win");
  const dlLinux = document.getElementById("dl-linux");
  const dlMacMeta = document.getElementById("dl-mac-meta");
  const dlWinMeta = document.getElementById("dl-win-meta");
  const dlLinuxMeta = document.getElementById("dl-linux-meta");

  if (heroBtn) {
    heroBtn.href = "#download";
  }

  fetch(API_URL, { headers: { Accept: "application/vnd.github+json" } })
    .then((res) => (res.ok ? res.json() : Promise.reject(res.status)))
    .then((releases) => {
      if (!Array.isArray(releases) || releases.length === 0) return;

      // Prefer newest non-prerelease (final) release with assets, falling back to newest non-draft release
      const rel =
        releases.find((r) => !r.draft && !r.prerelease && Array.isArray(r.assets) && r.assets.length > 0) ||
        releases.find((r) => !r.draft && Array.isArray(r.assets) && r.assets.length > 0) ||
        releases.find((r) => !r.draft) ||
        releases[0];

      const tag = rel.tag_name || "";
      const assets = Array.isArray(rel.assets) ? rel.assets : [];

      const macAsset = assets.find((a) => /macos.*\.zip$/i.test(a.name));
      const winAsset = assets.find((a) => /windows.*\.exe$/i.test(a.name));
      const linuxAsset = assets.find((a) => /linux.*\.tar\.gz$/i.test(a.name));

      if (tag && navVer) {
        navVer.textContent = tag;
      }
      if (tag && showcaseVer) {
        showcaseVer.textContent = `TinyDAW ${tag.replace(/^v/i, "")}`;
      }

      if (macAsset && dlMac) {
        dlMac.href = macAsset.browser_download_url;
        dlMac.textContent = `Download macOS ${tag} (${formatMB(macAsset.size)})`;
      }
      if (winAsset && dlWin) {
        dlWin.href = winAsset.browser_download_url;
        dlWin.textContent = `Download Windows ${tag} (${formatMB(winAsset.size)})`;
      }
      if (linuxAsset && dlLinux) {
        dlLinux.href = linuxAsset.browser_download_url;
        dlLinux.textContent = `Download Linux ${tag} (${formatMB(linuxAsset.size)})`;
      }

      if (heroBtn && heroLbl) {
        heroBtn.href = "#download";
        heroLbl.textContent = tag ? `Download TinyDAW (${tag})` : "Download TinyDAW";
        if (heroMeta) {
          heroMeta.textContent =
            "macOS (Apple Silicon) • Windows 64-bit Portable .exe • Linux x86_64";
        }
      }

      if (tag && dlSub) {
        dlSub.textContent = `Latest release: ${tag}. 100% portable native builds compiled on GitHub Actions — no installer, no account, no telemetry.`;
      }

      if (macAsset && dlMacMeta) {
        dlMacMeta.textContent = `${macAsset.name} • Ad-hoc signed (right-click → Open on first launch if Gatekeeper asks).`;
      }
      if (winAsset && dlWinMeta) {
        dlWinMeta.textContent = `${winAsset.name} • Zero DLLs or installation required — double-click and run.`;
      }
      if (linuxAsset && dlLinuxMeta) {
        dlLinuxMeta.textContent = `${linuxAsset.name} • Extract archive and run ./tinydaw.`;
      }
    })
    .catch(() => {
      // Graceful fallback: all buttons already point to GitHub Releases.
    });
})();
