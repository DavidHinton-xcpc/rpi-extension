/* Regression tests for the web-voice Web plugin:
 * 1. Space hold >300ms records without ever inserting a space; <=300ms types a space.
 * 2. Tapping the mic button toggles recording: tap to start, tap again to stop and transcribe.
 * 3. Toolbar buttons are icon-only, frameless, 12px icons, larger hit area and zero tap feedback.
 * 4. Recording, STT and polish timers update every 0.1s in the top toast (no button labels).
 * 5. Recording shows a volume-responsive waveform and has no max-duration cutoff.
 * 6. Sliding up while holding the initial mic press cancels: visible trace + top 取消语音 prompt, no STT request.
 * 7. DeepSeek STT endpoints receive a 16 kHz mono 16-bit PCM WAV upload instead of WebM.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test, type Page } from "@playwright/test";

const sessionId = "voice-session";
const capabilities = {
  protocol: "rpi",
  version: "9.9.9",
  piCompatibilityTarget: "1.2.0",
  supportedCommands: [
    "get_state",
    "get_messages",
    "get_history",
    "prompt",
    "set_model",
    "set_thinking_level",
  ],
  supportedActions: ["projects", "create_project"],
  parityComplete: false,
  webExtensions: [
    {
      name: "web-voice",
      version: "0.1.0-voice.6",
      ui: "/extensions/web-voice/voice-input.js",
      apiPrefix: "/api/v1/extensions/web-voice",
    },
  ],
};
const session = {
  sessionId,
  projectId: "project-a",
  title: "Voice input regression",
  status: "ready",
  createdAt: 1_800_000_000_000,
  updatedAt: 1_800_000_000_000,
};

const builtBundle = readFileSync(
  resolve(
    process.cwd(),
    "../../web-voice/web-assets/web_voice/ui/voice-input.js",
  ),
  "utf8",
);

async function mockHost(
  page: Page,
  sttBaseUrl = "http://127.0.0.1:1/v1",
  sttModel = "whisper-1",
) {
  await page.route("**/api/v1/**", (route) => {
    const { pathname } = new URL(route.request().url());
    const response = (data: unknown, command = "mock") => ({
      type: "response",
      command,
      success: true,
      data,
    });
    if (pathname.startsWith("/api/v1/extensions/web-voice/api/")) {
      if (pathname.endsWith("/config")) {
        return route.fulfill({
          json: {
            ok: true,
            config: {
              stt: {
                baseUrl: sttBaseUrl,
                model: sttModel,
                hasApiKey: true,
                headers: {},
              },
              polish: {
                baseUrl: "http://127.0.0.1:1/v1",
                model: "qwen-plus",
                hasApiKey: true,
                headers: {},
              },
              language: "zh",
              polishPrompt: "polish",
              presets: [],
              configPath: "/tmp/voice-input.json",
            },
          },
        });
      }
      if (pathname.endsWith("/stt")) {
        return route.fulfill({ json: { ok: true, text: "识别的文字" } });
      }
      if (pathname.endsWith("/polish")) {
        return route.fulfill({ json: { ok: true, text: "润色后的文字" } });
      }
      return route.fulfill({ json: { ok: true } });
    }
    if (pathname === "/api/v1/projects")
      return route.fulfill({
        json: {
          projects: [
            { id: "project-a", name: "task", path: "/workspace/task" },
          ],
          defaultProjectId: "project-a",
        },
      });
    if (pathname === "/api/v1/auth")
      return route.fulfill({ json: { required: false, authenticated: true } });
    if (pathname === "/api/v1/capabilities")
      return route.fulfill({ json: capabilities });
    if (pathname === "/api/v1/sessions")
      return route.fulfill({ json: { sessions: [session] } });
    if (pathname === `/api/v1/sessions/${sessionId}/open`)
      return route.fulfill({ json: session });
    if (pathname === `/api/v1/sessions/${sessionId}/snapshot`)
      return route.fulfill({
        json: {
          sessionId,
          messages: [],
          events: [],
          lastSeq: 0,
          leafId: null,
          pendingResume: false,
        },
      });
    if (pathname === `/api/v1/sessions/${sessionId}/events`)
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: 'event: ready\ndata: {"type":"ready"}\n\n',
      });
    if (pathname === `/api/v1/sessions/${sessionId}/commands`) {
      const body = route.request().postDataJSON() as { type?: string };
      if (body.type === "get_state")
        return route.fulfill({
          json: response({ modelId: "m", provider: "p" }, body.type),
        });
      if (body.type === "get_history")
        return route.fulfill({
          json: response(
            { records: [], total: 0, hasMore: false, openOperations: [] },
            body.type,
          ),
        });
      if (body.type === "get_queue")
        return route.fulfill({
          json: response({ items: [], count: 0 }, body.type),
        });
      return route.fulfill({ json: response({}, body.type) });
    }
    return route.fulfill({ json: response({}) });
  });

  await page.route("**/extensions/web-voice/voice-input.js", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/javascript; charset=utf-8",
      body: builtBundle,
    }),
  );
}

test("a missing UI warns, survives session selection and permits retry", async ({
  page,
}) => {
  await mockHost(page);
  const [voice] = capabilities.webExtensions;
  const warnings: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "warning") warnings.push(message.text());
  });
  // Force the failure before session selection resets the transcript.
  const warning = page.waitForEvent(
    "console",
    (message) =>
      message.type() === "warning" && message.text().includes(voice.ui),
  );
  await page.route("**/api/v1/projects", async (route) => {
    await warning;
    return route.fallback();
  });
  // Offer the same URL again to exercise the loader's retry and success cache.
  await page.route("**/api/v1/capabilities", (route) =>
    route.fulfill({
      json: { ...capabilities, webExtensions: [voice, voice, voice] },
    }),
  );
  let attempts = 0;
  await page.route(`**${voice.ui}`, (route) => {
    attempts++;
    return attempts === 1 ? route.fulfill({ status: 404 }) : route.fallback();
  });
  await page.goto(`/?session=${sessionId}`);
  await expect(page.locator(".composer-dock .vi-mic")).toBeVisible();
  await expect(page.locator(".transcript-note")).toHaveText(
    "Plugin web-voice UI failed to load.",
  );
  expect(warnings.filter((text) => text.includes(voice.ui))).toHaveLength(1);
  expect(attempts).toBe(2);
  const composer = page.locator(".composer textarea");
  await composer.fill("still editable");
  await expect(composer).toHaveValue("still editable");
});

test("voice UI module without register is ignored without breaking the host", async ({
  page,
}) => {
  await mockHost(page);
  const [voice] = capabilities.webExtensions;
  const warnings: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "warning") warnings.push(message.text());
  });
  await page.route(`**${voice.ui}`, (route) =>
    route.fulfill({ contentType: "text/javascript", body: "export {}" }),
  );
  await page.goto(`/?session=${sessionId}`);
  await expect(page.locator(".composer textarea")).toBeEditable();
  expect(warnings.filter((text) => text.includes(voice.ui))).toHaveLength(0);
});

for (const [failure, script] of [
  ["module evaluation", 'throw new Error("evaluation failed")'],
  [
    "async registration",
    'window.__RPI_WEB_EXTENSIONS__ = { "web-voice": { async register() { throw new Error("registration failed") } } }',
  ],
  [
    "registration",
    'window.__RPI_WEB_EXTENSIONS__ = { "web-voice": { register() { throw new Error("registration failed") } } }',
  ],
]) {
  test(`voice UI ${failure} failure leaves other plugins and the composer usable`, async ({
    page,
  }) => {
    await mockHost(page);
    await page.addInitScript(() =>
      localStorage.setItem("rpi-web-language", "zh"),
    );
    const [voice] = capabilities.webExtensions;
    const other = { name: "other", ui: "/extensions/other/entry.js" };
    await page.route("**/api/v1/capabilities", (route) =>
      route.fulfill({
        json: { ...capabilities, webExtensions: [voice, other] },
      }),
    );
    await page.route(`**${voice.ui}`, (route) =>
      route.fulfill({ contentType: "text/javascript", body: script }),
    );
    await page.route(`**${other.ui}`, (route) =>
      route.fulfill({
        contentType: "text/javascript",
        body: 'document.body.dataset.other = "ready"',
      }),
    );
    const warning = page.waitForEvent(
      "console",
      (message) =>
        message.type() === "warning" && message.text().includes(voice.ui),
    );
    await page.goto(`/?session=${sessionId}`);
    await warning;
    await expect(page.locator("body")).toHaveAttribute("data-other", "ready");
    await expect(page.locator(".transcript-note")).toHaveText(
      "插件 web-voice 界面加载失败。",
    );
    await expect(page.locator(".composer textarea")).toBeEditable();
  });
}

test.describe("web-voice core behaviors", () => {
  test.beforeEach(async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem("rpi-web-language", "zh");
      class MockMediaStreamTrack {
        stop() {}
      }
      class MockMediaStream {
        getTracks() {
          return [new MockMediaStreamTrack()];
        }
      }
      class MockMediaRecorder {
        static isTypeSupported() {
          return true;
        }
        state = "inactive";
        mimeType = "audio/webm";
        ondataavailable: ((ev: { data: Blob }) => void) | null = null;
        onerror: ((ev: unknown) => void) | null = null;
        onstop: (() => void) | null = null;
        constructor(_stream: unknown, _opts?: unknown) {}
        start(_timeslice?: number) {
          this.state = "recording";
        }
        requestData() {
          this.ondataavailable?.({
            data: new Blob([new Uint8Array(8192)]),
          });
        }
        stop() {
          this.state = "inactive";
          this.requestData();
          queueMicrotask(() => this.onstop?.());
        }
      }
      Object.defineProperty(navigator, "mediaDevices", {
        value: {
          getUserMedia: async () => new MockMediaStream(),
        },
        configurable: true,
      });
      (window as unknown as { MediaRecorder: unknown }).MediaRecorder =
        MockMediaRecorder;
    });
  });

  test("Space short press <=300ms types native space; long press >300ms records without spaces and never cuts off at 60s", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    await page.locator(".composer-dock .vi-mic").waitFor({ state: "visible" });

    // Toolbar controls are icon-only, frameless, 12px icons and zero feedback.
    const toolbarAudit = await page.evaluate(() => {
      const buttons = Array.from(
        document.querySelectorAll<HTMLButtonElement>(
          ".composer-dock .vi-tool-btn",
        ),
      );
      return buttons.map((button) => {
        const icon = button.querySelector("svg")!;
        const iconStyle = getComputedStyle(icon);
        const rect = button.getBoundingClientRect();
        return {
          text: (button.textContent || "").trim(),
          children: button.children.length,
          title: button.getAttribute("title"),
          width: rect.width,
          height: rect.height,
          iconWidth: parseFloat(iconStyle.width),
          iconHeight: parseFloat(iconStyle.height),
        };
      });
    });
    expect(toolbarAudit.map((item) => item.text)).toEqual(["", ""]);
    expect(toolbarAudit.map((item) => item.children)).toEqual([2, 1]);
    for (const item of toolbarAudit) {
      // Host-owned dock buttons carry the plugin title as tooltip/accessible label.
      expect(item.title).toBeTruthy();
      expect(item.iconWidth).toBe(12);
      expect(item.iconHeight).toBe(12);
      expect(item.width).toBeGreaterThanOrEqual(30);
      expect(item.height).toBeGreaterThanOrEqual(27);
    }

    const composer = page.locator(".composer textarea").first();
    await composer.click();
    await composer.fill("你好");

    // Short press (120ms): native space appears, recording never starts.
    await page.keyboard.down("Space");
    await page.waitForTimeout(120);
    await page.keyboard.up("Space");
    await expect(composer).toHaveValue("你好 ");
    await expect(page.locator(".vi-mic")).not.toHaveClass(/is-recording/);

    // Long press (>300ms): the single space typed at keydown is stripped,
    // recording starts, and OS key-repeat never appends spaces.
    // Measure from `is-recording` (mic opened + recorder.start() resolved),
    // NOT from keydown (which spends ~300ms in holdTimer before recording).
    await page.keyboard.down("Space");
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/, {
      timeout: 5000,
    });
    const recStart = Date.now();
    for (let i = 0; i < 5; i++) {
      await page.keyboard.down("Space");
      await page.waitForTimeout(30);
    }
    const remaining = Math.max(0, 600 - (Date.now() - recStart));
    await page.waitForTimeout(remaining);
    await page.keyboard.up("Space");
    await expect(composer).toHaveValue("你好 识别的文字");

    // Long recording (>60s) must NOT auto-stop. Mock Date.now inside the page
    // to advance virtual elapsed time without relying on wall-clock sleeps for
    // long durations; keep waits on real intervals via a separate wall clock.
    await composer.evaluate((el: HTMLTextAreaElement) => {
      el.value = "";
      el.setSelectionRange(0, 0);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await composer.focus();
    await page.evaluate(() => {
      const realNow = Date.now.bind(Date);
      let offset = 0;
      Date.now = () => realNow() + offset;
      (
        window as unknown as { __advanceNow: (ms: number) => void }
      ).__advanceNow = (ms: number) => {
        offset += ms;
      };
    });
    await page.keyboard.down("Space");
    // Trigger 300ms hold timer (wall-clock timer uses monotonic clock, unaffected by Date.now).
    await page.waitForTimeout(350);
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/);
    // Advance virtual recording time past the old 60s cutoff and let the 0.1s
    // interval repaint the elapsed toast (button labels no longer exist).
    await page.evaluate(() =>
      (
        window as unknown as { __advanceNow: (ms: number) => void }
      ).__advanceNow(61_000),
    );
    await expect(page.locator(".vi-toast")).toHaveText(
      /● 正在录音 61\.\ds（松开结束）/,
      { timeout: 3000 },
    );
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/);

    await page.keyboard.up("Space");
    await expect(page.locator(".vi-mic")).not.toHaveClass(/is-recording/);
  });

  test("recording, STT and polish timers tick every 0.1s in the top toast only", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await mockHost(page);
    await page.route("**/api/v1/extensions/web-voice/api/stt", (route) =>
      route.fulfill({ json: { ok: true, text: "延迟识别" } }),
    );
    await page.route("**/api/v1/extensions/web-voice/api/polish", (route) =>
      route.fulfill({ json: { ok: true, text: "延迟润色" } }),
    );
    await page.goto(`/?session=${sessionId}`);
    await page.locator(".composer-dock .vi-mic").waitFor({ state: "visible" });

    // Helper: sample a timer text over `durationMs` real ms and assert that the
    // observed displayed decimals advance in exact 0.1s steps (no 0.5s jumps).
    const assertTenthSecondTicks = async (
      selector: string,
      durationMs: number,
    ) => {
      const steps = await page.evaluate(
        ({ sel, duration }) =>
          new Promise<number[]>((resolve) => {
            const values: number[] = [];
            const read = () => {
              const el = document.querySelector(sel);
              const m = el?.textContent?.match(/(\d+\.\d)s/);
              if (m) {
                const v = parseFloat(m[1]);
                if (values.at(-1) !== v) values.push(v);
              }
            };
            read();
            const interval = window.setInterval(read, 20);
            window.setTimeout(() => {
              window.clearInterval(interval);
              read();
              resolve(values);
            }, duration);
          }),
        { sel: selector, duration: durationMs },
      );
      expect(
        steps.length,
        `${selector} must tick multiple times`,
      ).toBeGreaterThanOrEqual(3);
      const deltas = steps.slice(1).map((v, i) => +(v - steps[i]).toFixed(2));
      for (const d of deltas) {
        expect(
          d,
          `${selector} ticks must step by 0.1s, got steps ${steps.join(",")}`,
        ).toBeCloseTo(0.1, 1);
      }
    };

    const composer = page.locator(".composer textarea").first();
    await page.evaluate(() => {
      const origFetch = window.fetch.bind(window);
      (
        window as unknown as {
          __pendingResponses: Array<() => void>;
        }
      ).__pendingResponses = [];
      window.fetch = ((input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url.endsWith("/api/stt") || url.endsWith("/api/polish")) {
          return new Promise<Response>((resolve, reject) => {
            (
              window as unknown as {
                __pendingResponses: Array<() => void>;
              }
            ).__pendingResponses.push(() => {
              origFetch(input, init).then(resolve).catch(reject);
            });
          });
        }
        return origFetch(input, init);
      }) as typeof window.fetch;
    });
    const flushPending = () =>
      page.evaluate(() => {
        (
          window as unknown as { __pendingResponses: Array<() => void> }
        ).__pendingResponses
          .splice(0)
          .forEach((fn) => fn());
      });

    // 1) Polish timer (top toast only; icon buttons carry no text).
    await composer.fill("原始提示词");
    await page.locator(".vi-polish").click();
    await expect(page.locator(".vi-toast")).toContainText(/正在润色 \d+\.\ds/);
    await assertTenthSecondTicks(".vi-toast", 520);
    await expect(page.locator(".vi-polish")).toHaveText("");
    await flushPending();
    await expect(composer).toHaveValue("延迟润色");

    // 2) Recording timer (top toast only).
    await composer.evaluate((el: HTMLTextAreaElement) => {
      el.value = "";
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await page.locator(".vi-mic").dispatchEvent("pointerdown", {
      pointerId: 1,
      pointerType: "mouse",
      buttons: 1,
    });
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/);
    await assertTenthSecondTicks(".vi-toast", 520);
    await expect(page.locator(".vi-mic")).toHaveText("");
    // A plain tap release keeps recording (tap-to-toggle mode).
    await page.locator(".vi-mic").dispatchEvent("pointerup", {
      pointerId: 1,
      pointerType: "mouse",
      buttons: 0,
    });
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/);

    // 3) STT timer (top toast only), triggered by the second tap.
    await page.locator(".vi-mic").dispatchEvent("pointerdown", {
      pointerId: 2,
      pointerType: "mouse",
      buttons: 1,
    });
    await expect(page.locator(".vi-toast")).toContainText(
      /正在识别语音 \d+\.\ds/,
    );
    await assertTenthSecondTicks(".vi-toast", 520);
    await expect(page.locator(".vi-mic")).toHaveText("");
    await flushPending();
    await expect(composer).toHaveValue("延迟识别");
  });

  test("mic click toggles recording: tap starts, tap again stops and transcribes", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await mockHost(page);
    let sttCalls = 0;
    await page.route("**/api/v1/extensions/web-voice/api/stt", (route) => {
      sttCalls += 1;
      return route.fulfill({ json: { ok: true, text: "点按识别" } });
    });
    await page.goto(`/?session=${sessionId}`);
    const mic = page.locator(".composer-dock .vi-mic");
    await mic.waitFor({ state: "visible" });
    const composer = page.locator(".composer textarea").first();
    await composer.fill("起点");

    // First click/tap starts recording; releasing the pointer does NOT stop it.
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 61,
      pointerType: "touch",
      buttons: 1,
    });
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 61,
      pointerType: "touch",
      buttons: 0,
    });
    await expect(mic).toHaveClass(/is-recording/);
    await page.waitForTimeout(520);
    expect(sttCalls).toBe(0);

    // While recording the mic icon is replaced by the waveform bars.
    const waveAudit = await mic.evaluate((el) => {
      const wave = el.querySelector<HTMLElement>(".vi-mic-wave")!;
      const svg = el.querySelector<SVGSVGElement>("svg")!;
      return {
        waveBars: wave.querySelectorAll("i").length,
        waveDisplay: getComputedStyle(wave).display,
        iconDisplay: getComputedStyle(svg).display,
      };
    });
    expect(waveAudit.waveBars).toBe(5);
    expect(waveAudit.waveDisplay).not.toBe("none");
    expect(waveAudit.iconDisplay).toBe("none");

    // Second click stops recording, sends STT, and inserts the transcript.
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 62,
      pointerType: "touch",
      buttons: 1,
    });
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 62,
      pointerType: "touch",
      buttons: 0,
    });
    await expect.poll(() => sttCalls).toBe(1);
    await expect(composer).toHaveValue("起点 点按识别");
    await expect(mic).not.toHaveClass(/is-recording/);

    // After stopping, the idle mic icon returns.
    const idleIcon = await mic.evaluate((el) => {
      const wave = el.querySelector<HTMLElement>(".vi-mic-wave")!;
      const svg = el.querySelector<SVGSVGElement>("svg")!;
      return {
        waveDisplay: getComputedStyle(wave).display,
        iconDisplay: getComputedStyle(svg).display,
      };
    });
    expect(idleIcon.waveDisplay).toBe("none");
    expect(idleIcon.iconDisplay).not.toBe("none");
  });

  test("recording waveform tracks microphone amplitude continuously with real-time envelopes", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await page.addInitScript(() => {
      const state = { amplitude: 0.002, phase: 0 };
      (
        window as unknown as { __setWaveAmplitude: (value: number) => void }
      ).__setWaveAmplitude = (value: number) => {
        state.amplitude = value;
      };
      class MockAudioContext {
        state = "running";
        createMediaStreamSource() {
          return { connect() {}, disconnect() {} };
        }
        createAnalyser() {
          return {
            fftSize: 1024,
            smoothingTimeConstant: 0,
            getFloatTimeDomainData(samples: Float32Array) {
              // Simulate a 220Hz voice fundamental plus 3rd harmonic at 48kHz
              // (~4.6 samples per period in 1024-sample window? no: 220Hz at
              // 48kHz has 218 samples/period -> ~4.7 cycles per 1024 window).
              for (let i = 0; i < samples.length; i++) {
                const t = i / 48000;
                samples[i] =
                  state.amplitude *
                  (Math.sin(2 * Math.PI * 220 * t) * 0.8 +
                    Math.sin(2 * Math.PI * 660 * t) * 0.2);
              }
            },
          };
        }
        async resume() {}
        async close() {}
      }
      (window as unknown as { AudioContext: unknown }).AudioContext =
        MockAudioContext;
    });
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    const mic = page.locator(".composer-dock .vi-mic");
    await mic.waitFor({ state: "visible" });
    const composer = page.locator(".composer textarea").first();

    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 71,
      pointerType: "mouse",
      buttons: 1,
    });
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 71,
      pointerType: "mouse",
      buttons: 0,
    });
    await expect(mic).toHaveClass(/is-recording/);
    await expect(mic).toHaveAttribute("data-wave-state", "live");

    const centerHeight = async () =>
      mic
        .locator(".vi-mic-wave i")
        .nth(2)
        .evaluate((bar) => bar.getBoundingClientRect().height);
    const quietFloor = await centerHeight();
    expect(quietFloor).toBeLessThanOrEqual(4);

    // Soft speech (~0.02 peak => -34 dB): rises above silence, not full-scale.
    await page.evaluate(() =>
      (
        window as unknown as { __setWaveAmplitude: (value: number) => void }
      ).__setWaveAmplitude(0.02),
    );
    await expect.poll(centerHeight, { timeout: 3000 }).toBeGreaterThan(8);
    const softHeight = await centerHeight();

    // Louder speech (~0.12 peak => -18.4 dB): distinctly taller than soft.
    await page.evaluate(() =>
      (
        window as unknown as { __setWaveAmplitude: (value: number) => void }
      ).__setWaveAmplitude(0.12),
    );
    await expect
      .poll(centerHeight, { timeout: 3000 })
      .toBeGreaterThan(softHeight + 4);
    const loudHeight = await centerHeight();
    expect(loudHeight).toBeGreaterThan(15);

    // Envelope is progressive, not an instant jump on the very first frame:
    // from loud back to silence, bars decay smoothly rather than snapping.
    await page.evaluate(() =>
      (
        window as unknown as { __setWaveAmplitude: (value: number) => void }
      ).__setWaveAmplitude(0.001),
    );
    await expect.poll(centerHeight, { timeout: 3000 }).toBeLessThan(4.5);
    expect(loudHeight - softHeight).toBeGreaterThan(4);

    // Toast stays timer-only.
    await expect(page.locator(".vi-toast .vi-wave")).toHaveCount(0);
    const toastText = (await page.locator(".vi-toast").textContent()) || "";
    expect(toastText).toMatch(/^● 正在录音 \d+\.\ds$/);

    // Second tap stops and cleans up.
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 72,
      pointerType: "mouse",
      buttons: 1,
    });
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 72,
      pointerType: "mouse",
      buttons: 0,
    });
    await expect(composer).toHaveValue("识别的文字");
    await expect(mic).not.toHaveClass(/is-recording/);
  });

  test("recording waveform falls back to a static wave when AudioContext stays suspended", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await page.addInitScript(() => {
      class SuspendedAudioContext {
        state = "suspended";
        createMediaStreamSource() {
          return { connect() {}, disconnect() {} };
        }
        createAnalyser() {
          return {
            fftSize: 1024,
            smoothingTimeConstant: 0,
            getFloatTimeDomainData(samples: Float32Array) {
              samples.fill(0);
            },
          };
        }
        resume() {
          return Promise.resolve();
        }
        close() {
          this.state = "closed";
          return Promise.resolve();
        }
      }
      (window as unknown as { AudioContext: unknown }).AudioContext =
        SuspendedAudioContext;
    });
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    const mic = page.locator(".composer-dock .vi-mic");
    await mic.waitFor({ state: "visible" });

    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 81,
      pointerType: "touch",
      buttons: 1,
    });
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 81,
      pointerType: "touch",
      buttons: 0,
    });
    await expect(mic).toHaveAttribute("data-wave-state", "static", {
      timeout: 4000,
    });
    const staticHeights = await mic
      .locator(".vi-mic-wave i")
      .evaluateAll((bars) =>
        bars.map((bar) => bar.getBoundingClientRect().height),
      );
    expect(staticHeights[2]).toBeGreaterThan(staticHeights[0]);

    // Clean stop.
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 82,
      pointerType: "touch",
      buttons: 1,
    });
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 82,
      pointerType: "touch",
      buttons: 0,
    });
    await expect(mic).not.toHaveClass(/is-recording/);
  });

  test("Space long-press removes only the inserted space, never adjacent spaces or selected text", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    await page.locator(".composer-dock .vi-mic").waitFor({ state: "visible" });
    const composer = page.locator(".composer textarea").first();

    // Case A: pre-existing trailing spaces before caret. Starting from
    // "abc" + 2 spaces and long-pressing Space must return to EXACTLY the
    // original 2 spaces (remove only the newly typed 3rd space, not both).
    const originalA = "abc" + " ".repeat(2);
    await composer.fill(originalA);
    await composer.evaluate((el: HTMLTextAreaElement) => {
      el.focus();
      el.setSelectionRange(el.value.length, el.value.length);
    });
    await page.keyboard.down("Space");
    await page.waitForTimeout(360);
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/);
    await page.keyboard.up("Space");
    await expect(composer).toHaveValue(originalA);

    // Wait for transcription to finish and land in composer, then Case B.
    await expect(page.locator(".vi-mic")).not.toHaveClass(/is-recording/);
    await page.waitForTimeout(200);

    // Case B: replacing a selected range restores the original selected text.
    await composer.fill("hello world");
    await composer.evaluate((el: HTMLTextAreaElement) => {
      el.focus();
      el.setSelectionRange(6, 11); // select "world"
    });
    await page.keyboard.down("Space");
    await page.waitForTimeout(360);
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/);
    await page.keyboard.up("Space");
    await expect
      .poll(async () => {
        const v = await composer.inputValue();
        return v
          .replace(/识别的文字/g, "")
          .replace(/\s+/g, " ")
          .trim();
      })
      .toBe("hello world");
  });

  test("Space focused on a non-editable button is left alone (accessibility)", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    await page.locator(".composer-dock .vi-mic").waitFor({
      state: "visible",
    });
    await page.locator(".vi-polish").focus();
    await page.keyboard.down("Space");
    await page.waitForTimeout(350);
    await expect(page.locator(".vi-mic")).not.toHaveClass(/is-recording/);
    await page.keyboard.up("Space");
  });

  test("sliding up while holding the mic cancels with a visible trace and skips STT", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await mockHost(page);
    let sttCalls = 0;
    await page.route("**/api/v1/extensions/web-voice/api/stt", (route) => {
      sttCalls += 1;
      return route.fulfill({ json: { ok: true, text: "识别的文字" } });
    });
    await page.goto(`/?session=${sessionId}`);
    const mic = page.locator(".composer-dock .vi-mic");
    await mic.waitFor({ state: "visible" });
    const composer = page.locator(".composer textarea").first();
    await composer.fill("不要变");

    const rect = await mic.boundingBox();
    if (!rect) throw new Error("mic button has no bounding box");
    const cx = rect.x + rect.width / 2;
    const cy = rect.y + rect.height / 2;

    // Hold the mic and slide up past the trace start but below the cancel threshold.
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 41,
      pointerType: "touch",
      buttons: 1,
      clientX: cx,
      clientY: cy,
    });
    await expect(mic).toHaveClass(/is-recording/);
    await mic.dispatchEvent("pointermove", {
      bubbles: true,
      pointerId: 41,
      pointerType: "touch",
      buttons: 1,
      clientX: cx,
      clientY: cy - 24,
    });
    await expect(page.locator(".vi-cancel-trace")).toHaveClass(/is-visible/);
    await expect(page.locator(".vi-cancel-trace")).not.toHaveClass(/is-armed/);
    await expect(page.locator(".vi-toast")).toContainText("↑ 上滑取消语音");

    // Slide past the 64px cancel threshold -> armed, top prompt switches to 取消语音.
    await mic.dispatchEvent("pointermove", {
      bubbles: true,
      pointerId: 41,
      pointerType: "touch",
      buttons: 1,
      clientX: cx,
      clientY: cy - 80,
    });
    await expect(page.locator(".vi-cancel-trace")).toHaveClass(/is-armed/);
    await expect(page.locator(".vi-cancel-trace-label")).toHaveText(/取消语音/);
    await expect(page.locator(".vi-toast")).toHaveText("取消语音");
    const traceBox = await page.locator(".vi-cancel-trace-track").boundingBox();
    const micBox = await mic.boundingBox();
    expect(traceBox && micBox && traceBox.y < micBox.y).toBe(true);

    // Release while armed -> cancel, no STT request, nothing inserted, trace hidden.
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 41,
      pointerType: "touch",
      buttons: 0,
      clientX: cx,
      clientY: cy - 80,
    });
    await expect(page.locator(".vi-cancel-trace")).not.toHaveClass(
      /is-visible/,
    );
    await expect(page.locator(".vi-toast")).toContainText("已取消语音");
    await page.waitForTimeout(700);
    expect(sttCalls).toBe(0);
    await expect(composer).toHaveValue("不要变");
    await expect(mic).not.toHaveClass(/is-recording/);

    // Sliding back below the threshold before release disarms the cancel and
    // restores the normal recording toast (release then transcribes).
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 42,
      pointerType: "touch",
      buttons: 1,
      clientX: cx,
      clientY: cy,
    });
    await expect(mic).toHaveClass(/is-recording/);
    await mic.dispatchEvent("pointermove", {
      bubbles: true,
      pointerId: 42,
      pointerType: "touch",
      buttons: 1,
      clientX: cx,
      clientY: cy - 80,
    });
    await expect(page.locator(".vi-cancel-trace")).toHaveClass(/is-armed/);
    await mic.dispatchEvent("pointermove", {
      bubbles: true,
      pointerId: 42,
      pointerType: "touch",
      buttons: 1,
      clientX: cx,
      clientY: cy,
    });
    await expect(page.locator(".vi-cancel-trace")).not.toHaveClass(
      /is-visible/,
    );
    await expect(page.locator(".vi-toast")).toContainText(/正在录音/);
    await page.waitForTimeout(520);
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 42,
      pointerType: "touch",
      buttons: 0,
      clientX: cx,
      clientY: cy,
    });
    // Releasing the first tap no longer transcribes; a second tap does.
    await expect(mic).toHaveClass(/is-recording/);
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 43,
      pointerType: "touch",
      buttons: 1,
      clientX: cx,
      clientY: cy,
    });
    await expect.poll(() => sttCalls).toBe(1);
    await expect(composer).toHaveValue("不要变 识别的文字");
  });

  test("DeepSeek STT endpoints upload a 16kHz mono 16-bit PCM WAV recording", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await page.addInitScript(() => {
      // Browsers cannot decode a synthetic WebM blob without a real codec; stub
      // decodeAudioData so the WAV conversion path can be verified end-to-end
      // (header, sample rate, mono, 16-bit PCM, non-empty samples).
      class MockAudioContext {
        async decodeAudioData(_buffer: ArrayBuffer) {
          const sampleRate = 48000;
          const frames = 4800; // 0.1s
          const channel = new Float32Array(frames);
          for (let i = 0; i < frames; i++) {
            channel[i] = Math.sin((i / sampleRate) * 2 * Math.PI * 440) * 0.25;
          }
          return {
            duration: frames / sampleRate,
            sampleRate,
            numberOfChannels: 1,
            length: frames,
            getChannelData: () => channel,
          };
        }
        async close() {}
      }
      (window as unknown as { AudioContext: unknown }).AudioContext =
        MockAudioContext;
    });
    await mockHost(page, "https://api.deepseek.com/v1", "deepseek-asr");
    let sttBody: { audio?: string; mimeType?: string } | null = null;
    await page.route("**/api/v1/extensions/web-voice/api/stt", (route) => {
      sttBody = route.request().postDataJSON() as {
        audio?: string;
        mimeType?: string;
      };
      return route.fulfill({ json: { ok: true, text: "深度识别" } });
    });
    await page.goto(`/?session=${sessionId}`);
    const mic = page.locator(".vi-mic");
    await mic.waitFor({ state: "visible" });
    const composer = page.locator(".composer textarea").first();
    await composer.fill("测试");

    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 55,
      pointerType: "mouse",
      buttons: 1,
    });
    await expect(mic).toHaveClass(/is-recording/);
    await page.waitForTimeout(520);
    await mic.dispatchEvent("pointerup", {
      bubbles: true,
      pointerId: 55,
      pointerType: "mouse",
      buttons: 0,
    });
    await expect(mic).toHaveClass(/is-recording/);
    await mic.dispatchEvent("pointerdown", {
      bubbles: true,
      pointerId: 56,
      pointerType: "mouse",
      buttons: 1,
    });

    await expect(composer).toHaveValue("测试 深度识别");
    expect(sttBody).not.toBeNull();
    expect(sttBody?.mimeType).toBe("audio/wav");
    const buffer = Buffer.from(sttBody?.audio ?? "", "base64");
    expect(buffer.subarray(0, 4).toString("ascii")).toBe("RIFF");
    expect(buffer.subarray(8, 12).toString("ascii")).toBe("WAVE");
    expect(buffer.readUInt16LE(20)).toBe(1); // PCM
    expect(buffer.readUInt16LE(22)).toBe(1); // mono
    expect(buffer.readUInt32LE(24)).toBe(16000); // 16 kHz
    expect(buffer.readUInt16LE(34)).toBe(16); // 16-bit
    expect(buffer.readUInt32LE(40)).toBeGreaterThan(0);
  });
});

test.describe("mobile touch tap residue", () => {
  test.use({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });

  test("tapping mic and polish leaves no hover/active/focus/rpi-touch-press residue", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium CDP pseudo-state test");
    await page.addInitScript(() => {
      localStorage.setItem("rpi-web-language", "zh");
      class MockMediaStreamTrack {
        stop() {}
      }
      class MockMediaStream {
        getTracks() {
          return [new MockMediaStreamTrack()];
        }
      }
      class MockMediaRecorder {
        static isTypeSupported() {
          return true;
        }
        state = "inactive";
        mimeType = "audio/webm";
        ondataavailable: ((ev: { data: Blob }) => void) | null = null;
        onerror: ((ev: unknown) => void) | null = null;
        onstop: (() => void) | null = null;
        constructor(_stream: unknown, _opts?: unknown) {}
        start() {
          this.state = "recording";
        }
        requestData() {
          this.ondataavailable?.({
            data: new Blob([new Uint8Array(8192)]),
          });
        }
        stop() {
          this.state = "inactive";
          this.requestData();
          queueMicrotask(() => this.onstop?.());
        }
      }
      Object.defineProperty(navigator, "mediaDevices", {
        value: { getUserMedia: async () => new MockMediaStream() },
        configurable: true,
      });
      (window as unknown as { MediaRecorder: unknown }).MediaRecorder =
        MockMediaRecorder;
    });
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    await expect(page.locator(".vi-mic")).toBeVisible();

    const measure = async (selector: string) =>
      page.locator(selector).evaluate((el) => {
        const s = getComputedStyle(el);
        const icon = el.querySelector("svg")!;
        const iconStyle = getComputedStyle(icon);
        const rect = el.getBoundingClientRect();
        return {
          background: s.backgroundColor,
          border: s.borderTopWidth,
          color: s.color,
          opacity: s.opacity,
          tapHighlight: s.webkitTapHighlightColor,
          focused: document.activeElement === el,
          hasTouchClass: el.classList.contains("rpi-touch-press"),
          text: (el.textContent || "").trim(),
          iconWidth: parseFloat(iconStyle.width),
          iconHeight: parseFloat(iconStyle.height),
          width: rect.width,
          height: rect.height,
        };
      });

    const micIdle = await measure(".vi-mic");
    expect(micIdle.tapHighlight).toBe("rgba(0, 0, 0, 0)");
    expect(micIdle.border).toBe("0px");
    expect(micIdle.text).toBe("");
    expect(micIdle.iconWidth).toBe(12);
    expect(micIdle.iconHeight).toBe(12);
    // Coarse pointer hit area is enlarged for touch (>= 34px).
    expect(micIdle.width).toBeGreaterThanOrEqual(34);
    expect(micIdle.height).toBeGreaterThanOrEqual(34);
    const polishIdle = await measure(".vi-polish");
    await expect(page.locator(".composer-dock-settings")).toHaveCount(0);
    for (const idle of [polishIdle]) {
      expect(idle.border).toBe("0px");
      expect(idle.background).toBe("rgba(0, 0, 0, 0)");
      expect(idle.text).toBe("");
      expect(idle.iconWidth).toBe(12);
      expect(idle.width).toBeGreaterThanOrEqual(34);
      expect(idle.height).toBeGreaterThanOrEqual(34);
    }

    const cdp = await page.context().newCDPSession(page);
    await cdp.send("DOM.enable");
    await cdp.send("CSS.enable");
    const doc = await cdp.send("DOM.getDocument", { depth: -1 });

    // Polish button: tap -> residue must fully clear to idle transparent look.
    const polishNode = await cdp.send("DOM.querySelector", {
      nodeId: doc.root.nodeId,
      selector: ".vi-polish",
    });
    await cdp.send("CSS.forcePseudoState", {
      nodeId: polishNode.nodeId,
      forcedPseudoClasses: ["hover", "active"],
    });
    await page.locator(".vi-polish").tap();
    await page.waitForTimeout(250);
    await cdp.send("CSS.forcePseudoState", {
      nodeId: polishNode.nodeId,
      forcedPseudoClasses: [],
    });
    await page.waitForTimeout(120);
    const polishAfter = await measure(".vi-polish");
    expect(polishAfter.focused).toBe(false);
    expect(polishAfter.hasTouchClass).toBe(false);
    expect(polishAfter.opacity).toBe("1");
    expect(polishAfter.background).toBe(polishIdle.background);
    expect(polishAfter.color).toBe(polishIdle.color);
    expect(polishAfter.border).toBe(polishIdle.border);

    // Mic button: touch press -> release -> after STT returns to idle,
    // no :hover / :focus / :active background remains.
    const micNode = await cdp.send("DOM.querySelector", {
      nodeId: doc.root.nodeId,
      selector: ".vi-mic",
    });
    await cdp.send("CSS.forcePseudoState", {
      nodeId: micNode.nodeId,
      forcedPseudoClasses: ["hover"],
    });
    await page.evaluate(() => {
      const el = document.querySelector(".vi-mic")!;
      const rect = el.getBoundingClientRect();
      const x = rect.left + rect.width / 2;
      const y = rect.top + rect.height / 2;
      const opts = {
        bubbles: true,
        pointerType: "touch",
        pointerId: 77,
        clientX: x,
        clientY: y,
        buttons: 1,
      };
      el.dispatchEvent(new PointerEvent("pointerdown", opts));
    });
    await expect(page.locator(".vi-mic")).toHaveClass(/is-recording/);
    await page.evaluate(() => {
      const el = document.querySelector(".vi-mic")!;
      const rect = el.getBoundingClientRect();
      el.dispatchEvent(
        new PointerEvent("pointerup", {
          bubbles: true,
          pointerType: "touch",
          pointerId: 77,
          clientX: rect.left + rect.width / 2,
          clientY: rect.top + rect.height / 2,
          buttons: 0,
        }),
      );
    });
    await page.evaluate(() => {
      const el = document.querySelector(".vi-mic")!;
      const rect = el.getBoundingClientRect();
      el.dispatchEvent(
        new PointerEvent("pointerdown", {
          bubbles: true,
          pointerType: "touch",
          pointerId: 78,
          clientX: rect.left + rect.width / 2,
          clientY: rect.top + rect.height / 2,
          buttons: 1,
        }),
      );
      el.dispatchEvent(
        new PointerEvent("pointerup", {
          bubbles: true,
          pointerType: "touch",
          pointerId: 78,
          clientX: rect.left + rect.width / 2,
          clientY: rect.top + rect.height / 2,
          buttons: 0,
        }),
      );
    });
    await page.waitForTimeout(300);
    await cdp.send("CSS.forcePseudoState", {
      nodeId: micNode.nodeId,
      forcedPseudoClasses: [],
    });
    await page.waitForTimeout(120);
    const micAfter = await measure(".vi-mic");
    expect(micAfter.focused).toBe(false);
    expect(micAfter.hasTouchClass).toBe(false);
    expect(micAfter.background).toBe(micIdle.background);
    expect(micAfter.color).toBe(micIdle.color);
    expect(micAfter.border).toBe(micIdle.border);
    await expect(page.locator(".vi-mic")).toHaveCSS("opacity", "1");
    await cdp.detach();
  });

  test("transcription and polish apply text without focusing the composer or opening the soft keyboard", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await page.addInitScript(() => {
      localStorage.setItem("rpi-web-language", "zh");
      class MockMediaStreamTrack {
        stop() {}
      }
      class MockMediaStream {
        getTracks() {
          return [new MockMediaStreamTrack()];
        }
      }
      class MockMediaRecorder {
        static isTypeSupported() {
          return true;
        }
        state = "inactive";
        mimeType = "audio/webm";
        ondataavailable: ((ev: { data: Blob }) => void) | null = null;
        onerror: ((ev: unknown) => void) | null = null;
        onstop: (() => void) | null = null;
        constructor(_stream: unknown, _opts?: unknown) {}
        start() {
          this.state = "recording";
        }
        requestData() {
          this.ondataavailable?.({ data: new Blob([new Uint8Array(8192)]) });
        }
        stop() {
          this.state = "inactive";
          this.requestData();
          queueMicrotask(() => this.onstop?.());
        }
      }
      Object.defineProperty(navigator, "mediaDevices", {
        value: { getUserMedia: async () => new MockMediaStream() },
        configurable: true,
      });
      (window as unknown as { MediaRecorder: unknown }).MediaRecorder =
        MockMediaRecorder;
    });
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    const composer = page.locator(".composer textarea").first();
    const mic = page.locator(".vi-mic");
    await mic.waitFor({ state: "visible" });
    await composer.evaluate((el: HTMLTextAreaElement) => {
      const setter = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!;
      setter.call(el, "原始草稿");
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await expect(composer).toHaveValue("原始草稿");
    const composerFocused = () =>
      composer.evaluate((el) => document.activeElement === el);
    expect(await composerFocused()).toBe(false);

    // Tap to start recording, tap again to stop and transcribe.
    const rect = await mic.boundingBox();
    if (!rect) throw new Error("mic button has no bounding box");
    const tap = async (pointerId: number, buttons: number, type: string) => {
      await mic.dispatchEvent(type, {
        bubbles: true,
        pointerType: "touch",
        pointerId,
        clientX: rect.x + rect.width / 2,
        clientY: rect.y + rect.height / 2,
        buttons,
      });
    };
    await tap(91, 1, "pointerdown");
    await expect(mic).toHaveClass(/is-recording/);
    await page.waitForTimeout(520);
    await tap(91, 0, "pointerup");
    await tap(92, 1, "pointerdown");
    await tap(92, 0, "pointerup");
    // The host and browser can be slow under CI load; give the transcription
    // round-trip more than the five-second default before judging the value.
    await expect(composer).toHaveValue("原始草稿 识别的文字", {
      timeout: 20_000,
    });
    await page.waitForTimeout(120);
    expect(await composerFocused()).toBe(false);
    expect(
      await composer.evaluate(
        (el: HTMLTextAreaElement) =>
          document.activeElement === el || el.matches(":focus"),
      ),
    ).toBe(false);

    // Polish applies the result without focusing or positioning a caret either.
    await page.locator(".vi-polish").tap();
    await expect(composer).toHaveValue("润色后的文字", { timeout: 20_000 });
    await page.waitForTimeout(120);
    expect(await composerFocused()).toBe(false);
    expect(
      await composer.evaluate(
        (el: HTMLTextAreaElement) =>
          document.activeElement === el || el.matches(":focus"),
      ),
    ).toBe(false);

    // The user can still open the soft keyboard by tapping the composer.
    await composer.tap();
    expect(await composerFocused()).toBe(true);
  });

  test("explicit composer tap is the only action that focuses and shows a caret", async ({
    page,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "chromium-only");
    await page.addInitScript(() =>
      localStorage.setItem("rpi-web-language", "zh"),
    );
    await mockHost(page);
    await page.goto(`/?session=${sessionId}`);
    const composer = page.locator(".composer textarea").first();
    await composer.waitFor({ state: "visible" });
    const focused = () =>
      composer.evaluate((el) => document.activeElement === el);
    // Simulate a WebView that focuses the textarea when its value is set.
    await composer.evaluate((el: HTMLTextAreaElement) => {
      const proto = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!;
      Object.defineProperty(el, "value", {
        set(v: string) {
          proto.set!.call(el, v);
          if (!el.matches(":focus")) el.focus();
        },
        get() {
          return proto.get!.call(el);
        },
        configurable: true,
      });
    });
    expect(await focused()).toBe(false);

    // A draft update (as used by transcription / polish / queue restore)
    // must never leave focus or a caret on the composer, even when a WebView
    // focuses the textarea while its value is being written.
    await composer.evaluate((el: HTMLTextAreaElement) => {
      const proto = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!;
      Object.defineProperty(el, "value", {
        set(v: string) {
          proto.set!.call(el, v);
          if (!el.matches(":focus")) el.focus();
        },
        get() {
          return proto.get!.call(el);
        },
        configurable: true,
      });
    });
    await composer.evaluate((el: HTMLTextAreaElement) => {
      const proto = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!;
      proto.set!.call(el, "程序填入的文字");
      el.focus();
      el.setSelectionRange(el.value.length, el.value.length);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await expect(composer).toHaveValue("程序填入的文字");
    await page.waitForTimeout(120);
    expect(await focused()).toBe(false);

    // Clicking a dock button never focuses the composer.
    await page.locator(".vi-polish").tap();
    await page.waitForTimeout(120);
    expect(await focused()).toBe(false);

    // Only an explicit tap on the composer shows the caret / keyboard.
    await composer.tap();
    expect(await focused()).toBe(true);
  });
});
