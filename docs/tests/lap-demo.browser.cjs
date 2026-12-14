// E2E checks against the same Vue components used by the desktop app.
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const fs = require("node:fs");
const assert = require("node:assert/strict");
(async () => {
  const browser = await chromium.launch({
    headless: true,
    channel: process.env.LAP_BROWSER_CHANNEL || "chrome",
  });
  const page = await browser.newPage({
    viewport: { width: 1600, height: 1050 },
  });
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  const output = process.env.LAP_SCREENSHOT_DIR;
  const shot = async (name) => {
    if (output) {
      fs.mkdirSync(output, { recursive: true });
      await page.screenshot({
        path: output + "/" + name + ".png",
        fullPage: true,
      });
    }
  };
  const comp = (name) => page.locator('[data-demo-component="' + name + '"]');
  const waitCount = async (count) =>
    page.waitForFunction(
      (n) =>
        document.querySelectorAll("[data-thumbnail-container]").length === n,
      count,
    );
  try {
    if (process.env.LAP_GUIDE_URL) {
      for (const name of ["Try Lap in your browser", "Smart Albums", "Search settings", "Duplicates", "Map view", "Filmstrip view", "Dutch demo"]) {
        const guide = await browser.newPage();
        await guide.goto(process.env.LAP_GUIDE_URL);
        await guide.waitForFunction(() => document.querySelector("#app")?.__vue_app__);
        await guide.locator(".vp-doc").getByRole("link", { name, exact: true }).click();
        await guide.locator("#native-demo").waitFor();
        await guide.waitForFunction(() => window.__lapDemoUI?.config);
        assert.equal(await guide.locator(".not-found").count(), 0);
        await guide.close();
      }
      console.log("PASS: guide demo links navigate outside the VitePress router");
    }
    await page.goto(
      process.env.LAP_DEMO_URL || "http://127.0.0.1:4179/demos/lap/index.html",
    );
    await comp("FileInfo").waitFor();
    await page.waitForFunction(() =>
      [...document.querySelectorAll("[data-thumbnail-container] img")].some(
        (i) => i.complete && i.naturalWidth > 0,
      ),
    );
    assert.equal(
      await page.evaluate(() => window.__lapDemoBackend.state.photos.length),
      20,
    );
    const savedConfig = await page.evaluate(() => JSON.parse(JSON.stringify(window.__lapDemoUI.config.$state)));
    savedConfig.main.sidebarIndex = 4;
    savedConfig.leftPanel.show = false;
    savedConfig.settings.tabIndex = 9;
    savedConfig.settings.language = "en";
    savedConfig.settings.grid.viewMode = "grid";
    savedConfig.rightPanel.mode = "info";
    savedConfig.dedup.activeTab = "similar";
    for (const [hash, panel, settings, language, view] of [
      ["#panel=smart-albums", 2, null, "en"],
      ["#settings=search&lang=nl", 4, 5, "nl"],
      ["#panel=unknown&settings=unknown&lang=invalid", 4, null, "en"],
      ["", 4, null, "en"],
      ["#view=duplicates", 4, null, "en", "duplicates"],
      ["#view=map", 4, null, "en", "map"],
      ["#view=filmstrip", 4, null, "en", "filmstrip"],
      ["#view=unknown", 4, null, "en", "unknown"],
    ]) {
      const linked = await browser.newPage();
      const linkErrors = [];
      linked.on("pageerror", error => linkErrors.push(error.message));
      await linked.addInitScript(saved => localStorage.setItem("lap-native-config-v1", JSON.stringify(saved)), savedConfig);
      await linked.goto((process.env.LAP_DEMO_URL || "http://127.0.0.1:4179/demos/lap/index.html") + hash);
      await linked.waitForFunction(() => window.__lapDemoUI?.config);
      assert.equal(await linked.evaluate(() => window.__lapDemoUI.config.main.sidebarIndex), panel);
      assert.equal(await linked.evaluate(() => window.__lapDemoUI.config.settings.language), language);
      if (settings !== null) {
        await linked.locator(".demo-window.settings").waitFor();
        assert.equal(await linked.evaluate(() => window.__lapDemoUI.config.settings.tabIndex), settings);
      } else {
        assert.equal(await linked.locator(".demo-window.settings").count(), 0);
      }
      if (hash === "#panel=smart-albums") {
        await linked.locator('[data-demo-component="SmartAlbumList"]').waitFor();
        assert.equal(await linked.evaluate(() => window.__lapDemoUI.config.leftPanel.show), true);
      }
      if (view === "duplicates") {
        await linked.locator('[data-demo-component="DedupPane"]').waitFor();
        assert.equal(await linked.evaluate(() => window.__lapDemoUI.config.dedup.activeTab), "duplicates");
      } else if (view === "map") {
        await linked.locator(".photo-map-view").waitFor();
      } else if (view === "filmstrip" || view === "unknown") {
        assert.equal(await linked.evaluate(() => window.__lapDemoUI.config.settings.grid.viewMode), view === "unknown" ? "grid" : view);
      }
      assert.deepEqual(linkErrors, []);
      await linked.close();
    }
    console.log("PASS: direct demo links override saved state and ignore unknown parameters");
    if (process.env.LAP_DEMO_LINKS_ONLY) return;
    await shot("native-source");
    console.log("PASS: actual Home/Grid/FileInfo and loaded sample thumbnails");
    const rail = page.locator('.demo-workspace .fixed[data-tauri-drag-region] [data-demo-tooltip]');
    const chooseSection = async (index) => {
      const current = await page.evaluate(() => ({
        index: window.__lapDemoUI.config.main.sidebarIndex,
        shown: window.__lapDemoUI.config.leftPanel.show,
      }));
      if (current.index !== index || !current.shown)
        await rail.nth(index).click();
    };
    const components = [
      "Library",
      "AlbumList",
      "SmartAlbumList",
      "Tag",
      "Calendar",
      "Person",
      "Location",
      "Camera",
    ];
    for (let i = 0; i < components.length; i++) {
      await rail.nth(i).click();
      await comp(components[i]).waitFor();
      if (i === 2)
        await comp("SmartAlbumList")
          .getByText("Five-star photos", { exact: true })
          .waitFor();
      if (i === 3)
        await comp("Tag").getByText("Outdoors", { exact: true }).waitFor();
      if (i === 4) await comp("Calendar").getByText(/2025/).first().waitFor();
      if (i === 5)
        await comp("Person").getByText("Sophie", { exact: true }).waitFor();
      if (i === 6)
        await comp("Location")
          .getByText(/Austria/)
          .first()
          .waitFor();
      if (i === 7)
        await comp("Camera")
          .getByText("Canon", { exact: true })
          .first()
          .waitFor();
      await shot("panel-" + i);
    }
    console.log("PASS: all eight native sidebar components and sample content");
    await rail.nth(1).click();
    await page
      .locator("[data-album-list-root]")
      .getByText("Sample-Wikimedia", { exact: true })
      .first()
      .dblclick();
    const root = page
      .locator(
        '[data-folder-tree-root] [data-file-drop-path="/Pictures/Sample-Wikimedia"]',
      )
      .first();
    await root.locator("svg").first().click();
    await comp("AlbumList").getByText("Travel 2024", { exact: true }).waitFor();
    await comp("AlbumList").getByText("Nature 2025", { exact: true }).click();
    await waitCount(10);
    await shot("album-tree");
    await rail.nth(2).click();
    await comp("SmartAlbumList")
      .getByText("Five-star photos", { exact: true })
      .click();
    await waitCount(5);
    await comp("SmartAlbumList")
      .getByText("Favorite photos", { exact: true })
      .click();
    await waitCount(4);
    await comp("SmartAlbumList")
      .getByRole("button", { name: "New smart album", exact: true })
      .click();
    await page.getByText("All rules", { exact: true }).waitFor();
    await shot("smart-editor");
    await page.keyboard.press("Escape");
    console.log("PASS: album folder tree and smart rules/editor");
    await chooseSection(0);
    await comp("Library").getByText("All items", { exact: true }).click();
    await waitCount(20);
    await page.getByRole('button', { name: 'Search', exact: true }).click();
    await page.locator('#toolbar-search-input').fill('unlikely-search-no-results');
    await page.locator('#toolbar-search-input').press('Enter');
    await waitCount(0);
    await page.getByRole('button', { name: 'Clear search', exact: true }).click();
    await waitCount(20);
    console.log('PASS: toolbar search submission and clearing');
    await page.locator('.demo-workspace button[aria-expanded]').first().click();
    const filters = page.getByRole('dialog', { name: 'Filters', exact: true });
    await filters.getByRole('button', { name: 'Favorited', exact: true }).click();
    const favoriteCount = await page.evaluate(() => window.__lapDemoBackend.state.photos.filter(p => p.favorite && !p.deleted).length);
    await waitCount(favoriteCount);
    await filters.getByRole('button', { name: 'Reset filters', exact: true }).click();
    await waitCount(20);
    await page.keyboard.press('Escape');
    console.log('PASS: filter panel predicates and reset');
    const dragSource = page.locator("[data-thumbnail-container]").first(),
      dragTarget = page.locator('[data-collection-drop-id="2"]');
    const src = await dragSource.boundingBox(),
      dest = await dragTarget.boundingBox();
    await page.mouse.move(src.x + src.width / 2, src.y + src.height / 2);
    await page.mouse.down();
    await page.mouse.move(dest.x + dest.width / 2, dest.y + dest.height / 2, {
      steps: 16,
    });
    await page.mouse.up();
    await page.waitForFunction(() =>
      window.__lapDemoBackend.state.photos.some((p) =>
        p.collectionIds.includes(2),
      ),
    );
    console.log("PASS: original drag/drop adds sample photo to a collection");

    await rail.last().click();
    await page.locator(".demo-window.settings").waitFor();
    const tabs = page.locator(".demo-window.settings .w-40 > div");
    assert.equal(await tabs.count(), 9);
    const expected = [
      "LANGUAGE & REGION",
      "GRID",
      "NAVIGATION",
      "PAIRED FILES",
      "IMPORT METADATA",
      "PHOTO SEARCH",
      "THUMBNAIL CACHE",
      "GLOBAL",
      "Version",
    ];
    for (let i = 0; i < expected.length; i++) {
      await tabs.nth(i).click();
      const content = await page.locator(".demo-window").innerText();
      assert(content.toUpperCase().includes(expected[i].toUpperCase()), `Missing ${expected[i]} in Settings tab ${i}`);
      await shot("settings-" + i);
    }
    await tabs.nth(0).click();
    const mode = page
      .locator(".demo-window.settings")
      .getByText("Color mode", { exact: true })
      .locator("../..")
      .locator("select");
    await mode.selectOption("0");
    await page.waitForFunction(
      () => document.documentElement.dataset.theme === "light",
    );
    await mode.selectOption("1");
    await tabs.nth(1).click();
    const placement = () =>
      page
        .locator(".demo-window.settings")
        .getByText("Filmstrip placement", { exact: true })
        .locator("../..")
        .locator("select");
    await placement().selectOption("1");
    await page
      .getByRole("button", { name: "Close dialog", exact: true })
      .click();
    console.log(
      "PASS: all nine original Settings pages and live appearance change",
    );
    await chooseSection(0);
    await comp("Library").getByText("All items", { exact: true }).click();
    await waitCount(20);
    await page.getByRole("button", { name: "Filmstrip", exact: true }).click();
    const previewReady = () =>
      page.waitForFunction(() =>
        [
          ...document.querySelectorAll(".demo-workspace .slide-wrapper img"),
        ].some((i) => i.complete && i.naturalWidth > 0),
      );
    await previewReady();
    await shot("filmstrip-native");
    for (const position of ["0", "2", "3", "1"]) {
      await rail.last().click();
      await tabs.nth(1).click();
      await placement().selectOption(position);
      await page
        .getByRole("button", { name: "Close dialog", exact: true })
        .click();
      await previewReady();
      assert.equal(
        await page.evaluate(
          () => window.__lapDemoUI.config.settings.grid.previewPosition,
        ),
        Number(position),
      );
    }
    await page
      .getByRole("button", { name: "Justified view", exact: true })
      .click();
    await page.waitForFunction(
      () => window.__lapDemoUI.config.settings.grid.viewMode === "grid",
    );
    console.log("PASS: filmstrip preview and all four placements");
    await page
      .getByRole("button", { name: "Bulk actions", exact: true })
      .click();
    const selection = comp("SelectionPanel");
    await selection.waitFor();
    for (const name of [
      "Select all",
      "Deselect all",
      "Invert selection",
      "Move in library...",
      "Move to folder...",
      "Copy to folder...",
      "Rename...",
      "Move to trash",
      "Compare...",
      "Create collage...",
      "Refresh file info",
    ])
      assert.equal(
        await selection.getByRole("button", { name, exact: true }).count(),
        1,
        name,
      );
    await selection
      .getByRole("button", { name: "Select all", exact: true })
      .click();
    for (const [name, label] of [
      ["Compare...", "imageviewer"],
      ["Create collage...", "montage"],
      ["Compare...", "imageviewer"],
    ]) {
      await selection.getByRole("button", { name, exact: true }).click();
      const dialog = page.getByRole("dialog", { name: label, exact: true });
      await dialog.waitFor();
      await dialog.locator("img").first().waitFor({ state: "attached" });
      await dialog.getByRole("button", { name: "Close dialog", exact: true }).click();
      await dialog.waitFor({ state: "detached" });
    }
    await selection.getByRole("button", { name: /^Favorite/ }).click();
    await page.waitForFunction(() =>
      window.__lapDemoBackend.state.photos.every((p) => p.favorite),
    );
    await selection.getByRole("button", { name: /^3 stars/ }).click();
    await page.waitForFunction(() =>
      window.__lapDemoBackend.state.photos.every((p) => p.rating === 3),
    );
    await shot("selection-native");
    await selection
      .getByRole("button", { name: "Tags...", exact: true })
      .click();
    await page.getByText("Outdoors", { exact: true }).last().waitFor();
    await page.keyboard.press("Escape");
    await selection
      .getByRole("button", { name: "Collections...", exact: true })
      .click();
    await page.getByText("For printing", { exact: true }).last().waitFor();
    await page.keyboard.press("Escape");
    await selection
      .getByRole("button", { name: "Rename...", exact: true })
      .click();
    await page.getByText("Preview", { exact: true }).last().waitFor();
    await page.keyboard.press("Escape");
    await selection
      .getByRole("button", { name: "Close", exact: true })
      .click();
    await page.locator("[data-thumbnail-container]").first().click({ button: "right" });
    await page.getByText("Edit...", { exact: true }).last().click();
    const editor = page.getByRole("dialog", { name: "imageeditor", exact: true });
    await editor.locator("img").first().waitFor({ state: "attached" });
    await editor.getByRole("button", { name: "Close dialog", exact: true }).click();
    await editor.waitFor({ state: "detached" });
    console.log("PASS: native multi-select actions, batch edits and dialogs");
    await page
      .getByRole("button", { name: "Duplicates", exact: true })
      .click();
    const dedup = comp("DedupPane");
    await dedup.getByText("Duplicate Sets", { exact: true }).waitFor().catch(async (error) => {
      console.error(await dedup.innerText(), errors);
      throw error;
    });
    await page.waitForFunction(() =>
      window.__lapDemoBackend.commands.some(
        (c) => c.command === "dedup_list_groups",
      ),
    );
    await shot("dedup-native");
    await dedup
      .getByRole("tab", { name: "Similar Images", exact: true })
      .click();
    await dedup
      .getByRole("button", { name: "Analyze similar images", exact: true })
      .click();
    await dedup.getByText("Similar Sets", { exact: true }).waitFor();
    await shot("similar-native");
    await dedup
      .getByRole("tab", { name: "Duplicates", exact: true })
      .click();
    const keep = dedup.getByRole("button", { name: "Keep", exact: true }).last();
    await keep.locator("../..").hover();
    await keep.click();
    assert(
      await page.evaluate(() =>
        window.__lapDemoBackend.commands.some(
          (c) => c.command === "dedup_set_keep",
        ),
      ),
    );
    await dedup.locator('input[type="checkbox"]').check();
    await dedup
      .getByRole("button", { name: "Move selected to trash", exact: true })
      .click();
    await page.waitForFunction(
      () =>
        window.__lapDemoBackend.state.photos.filter((p) => p.deleted).length ===
        1,
    );
    console.log(
      "PASS: native duplicate/similar scan, keep and single-file trash",
    );
    const info = comp("FileInfo");
    if (!(await info.isVisible()))
      await page.getByRole("button", { name: "Info", exact: true }).click();
    await info.waitFor();
    await page.locator("[data-thumbnail-container]").first().click();
    await page.keyboard.press("m");
    await page.locator("#metadata-e_title").fill("Edited demo title");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await info.getByText("Edited demo title", { exact: true }).waitFor();
    const histogram = info.getByRole("button", { name: "Histogram", exact: true });
    await histogram.click();
    const histogramPanel = info.locator('svg[viewBox="0 0 256 64"]');
    await histogramPanel.waitFor();
    assert(await info.locator('img').first().isVisible());
    await shot("info-native");
    await histogram.click();
    await histogramPanel.waitFor({ state: 'detached' });
    assert(await info.locator('img').first().isVisible());
    console.log("PASS: actual FileInfo metadata, persistent thumbnail and optional histogram");
    assert.deepEqual(errors, []);
    if (process.argv.includes("--site")) {
      await page.goto("http://127.0.0.1:4180/lap/", {
        waitUntil: "domcontentloaded",
      });
      const features = page.getByRole("region", { name: "Features", exact: true });
      await features.getByRole("heading", { name: "Local AI search", exact: true }).waitFor();
      assert.equal(await features.locator("article").count(), 8);
      assert.equal(await features.locator("img, svg, iframe").count(), 0);
      assert.equal(await page.locator("iframe").count(), 0);
      await page.setViewportSize({ width: 390, height: 844 });
      assert.equal(await features.locator("article").evaluateAll(cards =>
        new Set(cards.map(card => card.getBoundingClientRect().left)).size,
      ), 1);
      await shot("homepage-mobile");
      await page.setViewportSize({ width: 1280, height: 900 });
      assert.equal(await features.locator("article").evaluateAll(cards =>
        new Set(cards.slice(0, 2).map(card => card.getBoundingClientRect().top)).size,
      ), 1);
      await shot("homepage-features");
      await page.getByRole("link", { name: "Demo", exact: true }).click();
      await page.waitForURL("**/lap/demos/lap/index.html", {
        waitUntil: "domcontentloaded",
      });
      await comp("FileInfo").waitFor();
      console.log("PASS: text-only homepage features and standalone Demo navigation");
    }
    console.log("PASS: no browser exceptions");
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
