/**
 * web-voice — Web UI plugin for rpi-web.
 *
 * Mounted automatically when the `web-voice` extension is installed.
 *
 * - Tap the mic button to start recording, then tap it again to stop,
 *   transcribe and insert at the current caret. Desktop Space hold >300ms keeps
 *   working as push-to-talk; short Space presses keep native space input.
 * - While the first mic press is still held, sliding upward shows a vertical
 *   cancel trace and a top "取消语音" prompt; releasing past the threshold
 *   discards the recording without sending any STT request. A plain tap release
 *   keeps recording until the next tap stops it.
 * - Recording replaces the mic icon with a waveform driven in real time by
 *   microphone loudness (dB envelope), while the top toast shows only the 0.1s
 *   timer; falls back to a static wave if AudioContext stays suspended.
 *   0.1s phase timer. Composer toolbar controls stay icon-only and frameless
 *   (12px icons matching the 12px host Paperclip icon) with zero hover / active
 *   / focus / tap feedback on any pointer.
 * - Survives the permission-dialog race for Space push-to-talk: if the key is
 *   released before `getUserMedia()` resolves, the stream is immediately closed
 *   and a clear toast asks the user to hold Space again — never leaving an
 *   orphaned recording running.
 * - Self-contained toast feedback (no reliance on the chat `note` row list) and
 *   dual-path composer insertion (host bridge + native React value setter).
 */

const API = "/api/v1/extensions/web-voice/api";
// Space push-to-talk threshold: <= HOLD_MS keeps native space input, > HOLD_MS starts recording.
const HOLD_MS = 300;
const MIN_RECORD_MS = 450;
// No client-side max recording duration: self-hosted ASR has no duration cap, so
// recording continues until Space is released or the mic button is tapped again.
const TIMER_TICK_MS = 100;
const REQUEST_TIMEOUT_MS = 0; // 0 = no client-side timeout on long recordings' STT / polish calls
// Upward swipe-to-cancel gesture while the tap-to-start press is still held.
const CANCEL_TRACE_START_PX = 8;
const CANCEL_SWIPE_PX = 64;
// Live waveform bars shown in place of the mic icon while recording.
// Levels are computed from float time-domain samples in dBFS (-48..-14 dB)
// with an asymmetric envelope (fast attack, gentle release) per bar slice.
const WAVE_BAR_COUNT = 5;
const WAVE_BAR_WEIGHTS = [0.62, 0.88, 1, 0.88, 0.62];
const WAVE_MIN_PX = 3;
const WAVE_MAX_PX = 20;
const WAVE_DB_FLOOR = -52;
const WAVE_DB_CEIL = -18;
// Time constants in ms: ~30ms attack, ~160ms release (no perceivable lag,
// no sudden jumps to full scale on consonant transients).
const WAVE_ATTACK_MS = 28;
const WAVE_RELEASE_MS = 150;
// If AudioContext cannot leave "suspended" (mobile webview gesture lock), fall
// back to a clean static waveform instead of fake or frozen bars.
const WAVE_SUSPEND_FALLBACK_MS = 1200;
const STATIC_WAVE_HEIGHTS_PX = [9, 15, 20, 14, 9];
// Speech-to-text services (e.g. DeepSeek ASR) require 16-bit PCM WAV or Ogg
// Opus; browsers record WebM/MP4, so recordings are converted to 16 kHz mono
// WAV client-side before upload. The generic OpenAI/DashScope endpoints accept
// WAV too.
const STT_SAMPLE_RATE = 16000;

function formatElapsedSeconds(ms: number): string {
  return (Math.max(0, ms) / 1000).toFixed(1);
}

function isComposingEvent(e: KeyboardEvent): boolean {
  return e.isComposing || e.keyCode === 229;
}

function isSpaceEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement)
    return !target.readOnly && !target.disabled;
  if (target instanceof HTMLInputElement) {
    if (target.disabled || target.readOnly) return false;
    return [
      "text",
      "search",
      "url",
      "tel",
      "password",
      "email",
      "number",
    ].includes(target.type);
  }
  return target.getAttribute("role") === "textbox";
}

function isInteractiveSpaceTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (isSpaceEditableTarget(target)) return false;
  if (
    target.closest(
      '[role="button"], [role="menuitem"], [role="option"], a[href], summary',
    )
  )
    return true;
  return (
    target instanceof HTMLButtonElement || target instanceof HTMLSelectElement
  );
}

interface ComposerHost {
  getElement: () => HTMLTextAreaElement | null;
  getDraft: () => string;
  setDraft: (value: string) => void;
  isDisabled: () => boolean;
  isMobile: () => boolean;
  note: (message: string) => void;
}

interface ExtensionHostBridge extends ComposerHost {
  apiVersion: number;
  name: string;
  title?: string;
  version?: string;
  apiPrefix?: string;
  registerSlot: (registration: {
    id?: string;
    slot?: "composer-1" | "composer-2" | "composer-3" | "composer-4";
    title: string;
    order?: number;
    mount: (button: HTMLButtonElement) => void | (() => void);
  }) => () => void;
  registerSettingsSection: (registration: {
    id: string;
    title: string;
    description?: string;
    order?: number;
    render: (container: HTMLElement) => void | (() => void);
  }) => () => void;
  registerToolbar: (registration: {
    id: string;
    title: string;
    icon: string;
    order?: number;
    onPress: () => void;
  }) => () => void;
}

interface PublicConfig {
  stt: EndpointPublic;
  polish: EndpointPublic;
  language: string;
  polishPrompt: string;
  presets: Array<{ id: string; label: string; baseUrl: string; model: string }>;
  configPath: string;
}

interface EndpointPublic {
  baseUrl: string;
  model: string;
  hasApiKey: boolean;
  headers: Record<string, string>;
}

declare global {
  interface Window {
    __RPI_WEB_EXTENSIONS__?: Record<
      string,
      { register: (host: unknown) => () => void }
    >;
  }
}

function tr(zh: string, en: string): string {
  const lang = (
    document.documentElement.lang ||
    navigator.language ||
    ""
  ).toLowerCase();
  return lang.startsWith("zh") ? zh : en;
}

async function apiRequest<T>(path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { "x-rpi-web": "1" };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  // Long recordings are allowed to transcribe for as long as the backend needs.
  const controller = new AbortController();
  const timer =
    REQUEST_TIMEOUT_MS > 0
      ? window.setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS)
      : null;
  try {
    const response = await fetch(`${API}${path}`, {
      method: body === undefined ? "GET" : "POST",
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      credentials: "same-origin",
      signal: controller.signal,
    });
    let data: Record<string, unknown> = {};
    try {
      data = (await response.json()) as Record<string, unknown>;
    } catch {
      throw new Error(
        tr(
          `服务器响应异常（HTTP ${response.status}）`,
          `Server error (HTTP ${response.status})`,
        ),
      );
    }
    if (!response.ok || data.ok === false) {
      throw new Error(String(data.error || `HTTP ${response.status}`));
    }
    return data as T;
  } finally {
    if (timer !== null) window.clearTimeout(timer);
  }
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result || "");
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(new Error("could not read recording"));
    reader.readAsDataURL(blob);
  });
}

/** Retries microphone constraints for Android WebView / Droitong containers that
 * cannot open WebRTC hardware audio processing (NotReadableError: Could not start
 * audio source). Turning off echoCancellation/noiseSuppression/autoGainControl
 * keeps Chromium from switching into MODE_IN_COMMUNICATION. */
function isRetryableCaptureError(error: unknown): boolean {
  const name = (error as { name?: string } | null)?.name || "";
  const msg = String(
    (error as { message?: string } | null)?.message || error || "",
  );
  if (
    name === "NotAllowedError" ||
    name === "PermissionDeniedError" ||
    name === "SecurityError"
  )
    return false;
  return (
    name === "NotReadableError" ||
    name === "AbortError" ||
    name === "OverconstrainedError" ||
    /could not start audio source/i.test(msg)
  );
}

async function openMicStream(): Promise<MediaStream> {
  const attempts: MediaStreamConstraints[] = [
    {
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    },
    {
      audio: {
        echoCancellation: false,
        noiseSuppression: true,
        autoGainControl: true,
      },
    },
    {
      audio: {
        echoCancellation: false,
        noiseSuppression: false,
        autoGainControl: false,
      },
    },
  ];
  let lastError: unknown = null;
  for (const constraints of attempts) {
    try {
      return await navigator.mediaDevices.getUserMedia(constraints);
    } catch (error) {
      lastError = error;
      if (!isRetryableCaptureError(error)) throw error;
    }
  }
  throw lastError;
}

function pickMime(): string {
  const candidates = [
    "audio/webm;codecs=opus",
    "audio/webm",
    "audio/mp4;codecs=mp4a.40.2",
    "audio/mp4",
    "audio/ogg;codecs=opus",
  ];
  for (const mime of candidates) {
    if (
      typeof MediaRecorder !== "undefined" &&
      MediaRecorder.isTypeSupported(mime)
    ) {
      return mime;
    }
  }
  return "";
}

function encodeMonoPcm16Wav(pcm: Int16Array, sampleRate: number): Blob {
  const dataBytes = pcm.length * 2;
  const buffer = new ArrayBuffer(44 + dataBytes);
  const view = new DataView(buffer);
  const ascii = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i++) {
      view.setUint8(offset + i, text.charCodeAt(i));
    }
  };
  ascii(0, "RIFF");
  view.setUint32(4, 36 + dataBytes, true);
  ascii(8, "WAVE");
  ascii(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  ascii(36, "data");
  view.setUint32(40, dataBytes, true);
  new Int16Array(buffer, 44, pcm.length).set(pcm);
  return new Blob([buffer], { type: "audio/wav" });
}

/**
 * Decode whatever container MediaRecorder produced (WebM/Opus on desktop
 * Chromium, MP4/AAC on Safari/iOS) and re-encode it as 16 kHz mono 16-bit PCM
 * WAV. Self-hosted STT providers such as DeepSeek ASR only accept PCM WAV or
 * Ogg Opus and reject browser WebM/MP4 uploads.
 */
async function convertBlobToWav(blob: Blob): Promise<Blob | null> {
  const AudioCtx =
    window.AudioContext ??
    (window as unknown as { webkitAudioContext?: typeof AudioContext })
      .webkitAudioContext;
  if (!AudioCtx) return null;
  const ctx = new AudioCtx();
  let decoded: AudioBuffer;
  try {
    decoded = await ctx.decodeAudioData(await blob.arrayBuffer());
  } catch {
    return null;
  } finally {
    try {
      await ctx.close();
    } catch {
      /* ignore context close failure */
    }
  }
  const targetRate = STT_SAMPLE_RATE;
  const sourceRate = decoded.sampleRate;
  const sourceLength = decoded.length;
  if (!sourceLength || !sourceRate) return null;
  const frames = Math.max(1, Math.round(decoded.duration * targetRate));
  const channels: Float32Array[] = [];
  for (let c = 0; c < Math.min(2, Math.max(1, decoded.numberOfChannels)); c++) {
    channels.push(decoded.getChannelData(c));
  }
  const pcm = new Int16Array(frames);
  const ratio = sourceRate / targetRate;
  for (let i = 0; i < frames; i++) {
    const pos = i * ratio;
    const i0 = Math.min(sourceLength - 1, Math.floor(pos));
    const i1 = Math.min(sourceLength - 1, i0 + 1);
    const frac = pos - i0;
    let sum = 0;
    for (const channel of channels) {
      const a = channel[i0] ?? 0;
      const b = channel[i1] ?? a;
      sum += a + (b - a) * frac;
    }
    let sample = sum / channels.length;
    sample = Math.max(-1, Math.min(1, sample));
    pcm[i] = sample < 0 ? sample * 0x8000 : sample * 0x7fff;
  }
  return encodeMonoPcm16Wav(pcm, targetRate);
}

/** Speech-to-text services such as DeepSeek ASR only accept 16-bit PCM WAV
 * (or Ogg Opus) and reject browser WebM/MP4 recordings; other endpoints keep
 * the compact original recording so long recordings stay small. */
function isDeepSeekSttEndpoint(endpoint: EndpointPublic | undefined): boolean {
  if (!endpoint) return false;
  const base = (endpoint.baseUrl || "").toLowerCase();
  const model = (endpoint.model || "").toLowerCase();
  return base.includes("deepseek.com") || model.startsWith("deepseek-asr");
}

function createStyles() {
  const style = document.createElement("style");
  style.textContent = `
.vi-btn{display:inline-flex;align-items:center;justify-content:center;gap:5px;min-height:28px;height:28px;padding:0 10px;border:1px solid var(--line,#d9d9e0);border-radius:7px;background:var(--bg,#fff);color:var(--text,#333);font-size:12px;cursor:pointer;user-select:none;-webkit-user-select:none;outline:none}
.vi-btn:focus,.vi-btn:focus-visible{outline:none;box-shadow:none}
.vi-mic{touch-action:none;position:relative;overflow:visible}
.vi-mic > svg{transition:opacity .12s}
.vi-mic-wave{display:none;align-items:center;justify-content:center;gap:1.5px;width:16px;height:20px;pointer-events:none}
.vi-mic-wave i{display:block;width:2px;height:3px;border-radius:1px;background:currentColor}
.vi-mic.is-recording > svg{display:none}
.vi-mic.is-recording .vi-mic-wave{display:inline-flex}
.vi-mic.is-recording,.composer-dock .composer-dock-button.vi-mic.is-recording{color:#e5484d}
.vi-cancel-trace{position:fixed;z-index:100001;display:none;flex-direction:column;align-items:center;gap:6px;width:72px;margin-left:-36px;pointer-events:none}
.vi-cancel-trace.is-visible{display:flex}
.vi-cancel-trace-label{padding:3px 10px;border-radius:999px;background:rgba(24,24,28,.88);color:#fff;font-size:11px;font-weight:600;line-height:1.3;white-space:nowrap;box-shadow:0 2px 10px rgba(0,0,0,.24)}
.vi-cancel-trace-track{position:relative;width:48px;height:120px}
.vi-cancel-trace-track::before{content:"";position:absolute;bottom:0;left:50%;width:4px;height:100%;margin-left:-2px;border-radius:2px;background:repeating-linear-gradient(to top,rgba(115,115,110,.6) 0 8px,transparent 8px 14px)}
.vi-cancel-trace-track::after{content:"";position:absolute;top:-2px;left:50%;width:24px;height:2px;margin-left:-12px;border-radius:1px;background:rgba(115,115,110,.45)}
.vi-cancel-trace-fill{position:absolute;bottom:0;left:50%;width:4px;height:var(--vi-cancel-fill,0%);margin-left:-2px;border-radius:2px;background:var(--muted,#73736e);transition:height .06s linear}
.vi-cancel-trace-thumb{position:absolute;left:50%;bottom:calc(var(--vi-cancel-fill,0%) - 13px);width:26px;height:26px;margin-left:-13px;border-radius:50%;border:2px solid var(--muted,#73736e);background:var(--bg,#fff);box-shadow:0 3px 12px rgba(0,0,0,.25);transition:bottom .06s linear,transform .08s,background-color .08s,border-color .08s}
.vi-cancel-trace-thumb::after{content:"";position:absolute;inset:6px;border-radius:50%;background:var(--muted,#73736e);opacity:.35}
.vi-cancel-trace.is-armed .vi-cancel-trace-label{background:#e5484d}
.vi-cancel-trace.is-armed .vi-cancel-trace-track::before{background:repeating-linear-gradient(to top,rgba(229,72,77,.85) 0 8px,transparent 8px 14px)}
.vi-cancel-trace.is-armed .vi-cancel-trace-track::after{background:rgba(229,72,77,.8)}
.vi-cancel-trace.is-armed .vi-cancel-trace-fill{background:#e5484d;box-shadow:0 0 10px rgba(229,72,77,.65)}
.vi-cancel-trace.is-armed .vi-cancel-trace-thumb{border-color:#e5484d;background:#e5484d;box-shadow:0 0 0 6px rgba(229,72,77,.18),0 3px 12px rgba(0,0,0,.25);transform:scale(1.08)}
.vi-cancel-trace.is-armed .vi-cancel-trace-thumb::after{background:#fff;opacity:.92}
.vi-toast{position:fixed;top:14px;left:50%;transform:translateX(-50%);z-index:100000;max-width:min(92vw,520px);padding:10px 16px;border-radius:10px;background:rgba(24,24,28,.94);color:#fff;font-size:13px;line-height:1.45;box-shadow:0 8px 28px rgba(0,0,0,.28);text-align:center;pointer-events:none;opacity:0;transition:opacity .16s;white-space:pre-wrap;word-break:break-word}
.vi-toast.is-visible{opacity:1}
.vi-toast.vi-error{background:rgba(185,28,28,.96)}
.vi-toast.vi-recording{background:rgba(185,28,28,.94);white-space:nowrap}
.vi-toast.vi-ok{background:rgba(24,120,68,.95)}
.vi-settings-form{display:flex;flex-direction:column;gap:8px}
.vi-settings-section{border:1px solid var(--line,#e3e3e8);border-radius:10px;padding:12px;margin-bottom:4px}
.vi-settings-section h4{margin:0 0 10px;font-size:13px}
.vi-row{display:flex;flex-direction:column;gap:4px;margin-bottom:9px}
.vi-row label{font-size:11px;color:var(--text-muted,#777)}
.vi-row input,.vi-row select,.vi-row textarea{width:100%;box-sizing:border-box;padding:6px 8px;border:1px solid var(--line,#d8d8e0);border-radius:6px;background:var(--bg,#fff);color:var(--text,#222);font-size:12px;font-family:inherit}
.vi-row textarea{min-height:74px;resize:vertical}
.vi-actions{display:flex;justify-content:flex-end;gap:8px;margin-top:6px}
.vi-error{color:#e5484d;font-size:12px;min-height:16px}
.vi-note{color:var(--text-muted,#777);font-size:11px;margin-top:6px;line-height:1.5}
`;
  document.head.appendChild(style);
}

const MIC_ICON = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" y1="19" x2="12" y2="22"/></svg>`;
const POLISH_ICON = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12 3 1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3Z"/><path d="m19 16 .8 2.2L22 19l-2.2.8L19 22l-.8-2.2L16 19l2.2-.8L19 16Z"/></svg>`;
function waveBarsMarkup(): string {
  return Array.from({ length: WAVE_BAR_COUNT }, () => "<i></i>").join("");
}

type Phase = "idle" | "starting" | "recording" | "transcribing" | "polishing";
type HoldSource = "pointer" | "key";

type TimerPurpose = "starting" | "recording" | "transcribing" | "polishing";

class VoiceInputPlugin {
  private host: ComposerHost | null = null;
  private micBtn: HTMLButtonElement | null = null;
  private polishBtn: HTMLButtonElement | null = null;
  private phase: Phase = "idle";
  private attempt = 0;
  private pointerHeld = false;
  private spaceHeld = false;
  private holdTriggered = false;
  private holdTarget: EventTarget | null = null;
  private spaceWasInserted = false;
  private spaceInputBeforeStart: number | null = null;
  private spaceInputReplacedEnd: number | null = null;
  private spaceOriginalSelectedText = "";
  private holdTimer: number | null = null;
  private stageTicker: number | null = null;
  private stageStartedAt = 0;
  private toastStage: TimerPurpose | null = null;
  private recordingMode: "toggle" | "space" | null = null;
  private waveRaf: number | null = null;
  private waveCtx: AudioContext | null = null;
  private waveSource: MediaStreamAudioSourceNode | null = null;
  private waveAnalyser: AnalyserNode | null = null;
  private waveSamples: Float32Array<ArrayBuffer> | null = null;
  private waveBarLevels: number[] = new Array(WAVE_BAR_COUNT).fill(0);
  private waveLastTickAt = 0;
  private waveStartedAt = 0;
  private waveState: "idle" | "starting" | "live" | "static" = "idle";
  private pointerId: number | null = null;
  private pointerStartY: number | null = null;
  private cancelArmed = false;
  private cancelTraceVisible = false;
  private cancelTraceEl: HTMLDivElement | null = null;
  private recorder: MediaRecorder | null = null;
  private stream: MediaStream | null = null;
  private chunks: Blob[] = [];
  private recordStartedAt = 0;
  private toastEl: HTMLDivElement | null = null;
  private toastTimer: number | null = null;
  private config: PublicConfig | null = null;

  constructor() {
    createStyles();
    void this.loadConfig();
    window.addEventListener("keydown", this.onKeyDown, true);
    window.addEventListener("keyup", this.onKeyUp, true);
    // Fallback in case the composer intercepts `input` from a space key before
    // default action or on keypress/beforeinput: block those only for long-press.
    window.addEventListener("beforeinput", this.onBeforeInput, true);
    window.addEventListener("keypress", this.onKeyPress, true);
    window.addEventListener("blur", this.onWindowBlur);
    document.addEventListener("visibilitychange", this.onVisibilityChange);
  }

  private stageToastText(stage: TimerPurpose): string {
    const secs = formatElapsedSeconds(Date.now() - this.stageStartedAt);
    switch (stage) {
      case "starting":
        return tr(`● 正在开启麦克风 ${secs}s`, `● Opening microphone ${secs}s`);
      case "recording":
        if (this.cancelArmed) {
          return tr("取消语音", "Release to cancel voice input");
        }
        if (this.cancelTraceVisible) {
          return tr("↑ 上滑取消语音", "↑ Slide up to cancel");
        }
        return this.recordingMode === "space"
          ? tr(
              `● 正在录音 ${secs}s（松开结束）`,
              `● Recording ${secs}s (release to finish)`,
            )
          : tr(`● 正在录音 ${secs}s`, `● Recording ${secs}s`);
      case "transcribing":
        return tr(`● 正在识别语音 ${secs}s`, `● Transcribing ${secs}s`);
      case "polishing":
        return tr(`● 正在润色 ${secs}s`, `● Polishing ${secs}s`);
    }
  }

  private refreshStageToast() {
    if (!this.toastStage || !this.toastEl) return;
    const text = this.stageToastText(this.toastStage);
    if (this.toastEl.textContent !== text) this.toastEl.textContent = text;
  }

  private ensureToast(): HTMLDivElement {
    if (!this.toastEl) {
      const el = document.createElement("div");
      el.className = "vi-toast";
      el.setAttribute("role", "status");
      el.setAttribute("aria-live", "polite");
      document.body.appendChild(el);
      this.toastEl = el;
    }
    return this.toastEl;
  }

  private updateStageToast() {
    this.refreshStageToast();
  }

  private startStageTimer(stage: TimerPurpose) {
    if (this.stageTicker !== null) window.clearInterval(this.stageTicker);
    this.stageStartedAt = Date.now();
    this.toastStage = stage;
    this.stageTicker = window.setInterval(
      () => this.updateStageToast(),
      TIMER_TICK_MS,
    );
    const kind = stage === "recording" ? "recording" : "info";
    this.notify(this.stageToastText(stage), kind, 0, false, true);
  }

  private stopStageTimer() {
    if (this.stageTicker !== null) {
      window.clearInterval(this.stageTicker);
      this.stageTicker = null;
    }
    this.toastStage = null;
  }

  private notify(
    text: string,
    kind: "info" | "error" | "recording" | "ok" = "info",
    durationMs = 4200,
    alsoChatNote = false,
    keepTimer = false,
  ) {
    const el = this.ensureToast();
    el.textContent = text;
    el.className = `vi-toast is-visible vi-${kind}`;
    if (this.toastTimer !== null) window.clearTimeout(this.toastTimer);
    this.toastTimer = null;
    if (!keepTimer) this.toastStage = null;
    if (durationMs > 0) {
      this.toastTimer = window.setTimeout(() => {
        el.classList.remove("is-visible");
      }, durationMs);
    }
    if (alsoChatNote) {
      try {
        this.host?.note?.(text);
      } catch {
        /* host bridge is best-effort */
      }
    }
  }

  private async loadConfig() {
    try {
      const res = await apiRequest<{ ok: boolean; config?: PublicConfig }>(
        "/config",
      );
      this.config = res.config ?? null;
    } catch {
      /* API may be briefly unavailable; keep defaults. */
    }
  }

  /** Generic host bridge: the host owns dock cells and the settings dialog. */
  private mountIntoHost(host: ExtensionHostBridge): () => void {
    this.host = host;
    const token = host.registerSlot({
      id: "dictate",
      slot: "composer-1",
      title: tr(
        "点按开始录音，再次点按结束并转文字（桌面端也可长按空格键 300ms）",
        "Tap to record, tap again to stop and transcribe (or hold Space >300ms)",
      ),
      order: 1,
      mount: (button) => {
        button.classList.add("vi-mic", "vi-tool-btn");
        button.innerHTML = `${MIC_ICON}<span class="vi-mic-wave" aria-hidden="true">${waveBarsMarkup()}</span>`;
        this.micBtn = button;
        this.bindMic(button);
        this.bindTouchFocusGuard(button);
        this.syncButtonUi();
        return () => {
          if (this.micBtn === button) this.micBtn = null;
        };
      },
    });
    const polishToken = host.registerSlot({
      id: "polish",
      slot: "composer-2",
      title: tr(
        "整理提示词逻辑，去除语气词",
        "Clean up filler words and organize the prompt",
      ),
      order: 2,
      mount: (button) => {
        button.classList.add("vi-polish", "vi-tool-btn");
        button.innerHTML = POLISH_ICON;
        this.polishBtn = button;
        button.addEventListener("click", this.onPolishClick);
        this.bindTouchFocusGuard(button);
        this.syncButtonUi();
        return () => {
          button.removeEventListener("click", this.onPolishClick);
          if (this.polishBtn === button) this.polishBtn = null;
        };
      },
    });
    const settingsToken = host.registerSettingsSection({
      id: "voice",
      title: tr("语音输入接口设置", "Voice Input settings"),
      description: tr(
        "配置语音识别 STT 与提示词润色的接口；保存到主机 ~/.rpi/agent/voice-input.json。",
        "Configure speech-to-text and prompt-polish endpoints; saved on the host at ~/.rpi/agent/voice-input.json.",
      ),
      order: 1,
      render: (container) => this.renderSettings(container),
    });
    return () => {
      token();
      polishToken();
      settingsToken();
      this.disposeWave();
      if (this.host === host) this.host = null;
    };
  }

  private ensureCancelTrace(): HTMLDivElement {
    if (!this.cancelTraceEl) {
      const el = document.createElement("div");
      el.className = "vi-cancel-trace";
      el.setAttribute("aria-hidden", "true");
      el.innerHTML =
        '<div class="vi-cancel-trace-label">↑ 上滑取消</div><div class="vi-cancel-trace-track"><div class="vi-cancel-trace-fill"></div><div class="vi-cancel-trace-thumb"></div></div>';
      document.body.appendChild(el);
      this.cancelTraceEl = el;
    }
    return this.cancelTraceEl;
  }

  private showCancelTrace(mic: HTMLButtonElement, dy: number) {
    const trace = this.ensureCancelTrace();
    const rect = mic.getBoundingClientRect();
    trace.style.left = `${rect.left + rect.width / 2}px`;
    trace.style.bottom = `${Math.max(0, window.innerHeight - rect.top + 10)}px`;
    trace.classList.add("is-visible");
    trace.classList.toggle("is-armed", this.cancelArmed);
    const label = trace.querySelector(".vi-cancel-trace-label");
    if (label) {
      label.textContent = this.cancelArmed
        ? tr("取消语音", "Cancel voice")
        : tr("↑ 上滑取消", "↑ Slide to cancel");
    }
    const pct = Math.max(0, Math.min(100, (dy / CANCEL_SWIPE_PX) * 100));
    trace.style.setProperty("--vi-cancel-fill", `${pct}%`);
  }

  private hideCancelTrace() {
    this.cancelTraceVisible = false;
    this.cancelArmed = false;
    this.cancelTraceEl?.classList.remove("is-visible", "is-armed");
    this.micBtn?.classList.remove("is-cancelling");
    this.refreshStageToast();
  }

  private cancelRecording() {
    const hadAttempt = this.phase === "starting" || this.phase === "recording";
    const recorder = this.recorder;
    this.recorder = null;
    this.chunks = [];
    this.pointerHeld = false;
    this.pointerId = null;
    this.pointerStartY = null;
    this.spaceHeld = false;
    this.recordingMode = null;
    this.hideCancelTrace();
    try {
      if (recorder && recorder.state !== "inactive") recorder.stop();
    } catch {
      /* ignore */
    }
    this.resetToIdle();
    if (hadAttempt) {
      this.notify(tr("已取消语音", "Voice input cancelled"), "info", 1600);
    }
  }

  private onPolishClick = () => {
    void this.polish();
  };

  private bindMic(mic: HTMLButtonElement) {
    mic.addEventListener("pointerdown", (e) => {
      if (e.pointerType === "mouse" && e.button !== 0) return;
      if (this.pointerHeld) return;
      e.preventDefault();
      e.stopPropagation();
      // Second tap stops an active tap-to-record session and sends it to STT.
      if (
        this.recordingMode === "toggle" &&
        (this.phase === "recording" || this.phase === "starting")
      ) {
        if (this.phase === "starting") this.cancelRecording();
        else this.finishRecordingAttempt(true);
        return;
      }
      this.ensureWaveAudioContext();
      this.pointerHeld = true;
      this.pointerId = e.pointerId;
      this.pointerStartY = e.clientY;
      this.hideCancelTrace();
      try {
        mic.setPointerCapture?.(e.pointerId);
      } catch {
        /* synthetic events or already-released pointers */
      }
      void this.startRecording("pointer");
    });
    mic.addEventListener("pointermove", (e) => {
      if (!this.pointerHeld || e.pointerId !== this.pointerId) return;
      if (this.phase !== "starting" && this.phase !== "recording") return;
      if (this.pointerStartY === null) return;
      const dy = this.pointerStartY - e.clientY;
      if (dy >= CANCEL_TRACE_START_PX) {
        this.cancelTraceVisible = true;
        this.cancelArmed = dy >= CANCEL_SWIPE_PX;
        this.showCancelTrace(mic, dy);
        mic.classList.add("is-cancelling");
        this.refreshStageToast();
      } else if (this.cancelTraceVisible) {
        this.hideCancelTrace();
        this.refreshStageToast();
      }
    });
    const onPointerEnd = (e: PointerEvent) => {
      if (!this.pointerHeld) return;
      if (this.pointerId !== null && e.pointerId !== this.pointerId) return;
      const cancelled = this.cancelArmed;
      this.pointerHeld = false;
      this.pointerId = null;
      this.pointerStartY = null;
      try {
        if (mic.hasPointerCapture?.(e.pointerId))
          mic.releasePointerCapture(e.pointerId);
      } catch {
        /* ignore */
      }
      this.hideCancelTrace();
      if (cancelled) {
        this.cancelRecording();
        return;
      }
      // A plain tap keeps recording until the next tap stops it; Space
      // push-to-talk still stops on key release via releaseRecording().
      if (this.recordingMode === "space") this.releaseRecording("pointer");
    };
    mic.addEventListener("pointerup", onPointerEnd);
    mic.addEventListener("pointercancel", onPointerEnd);
    mic.addEventListener("lostpointercapture", (e) => {
      if (this.pointerHeld && this.pointerId === e.pointerId && e.buttons === 0)
        onPointerEnd(e);
    });
    mic.addEventListener("contextmenu", (e) => e.preventDefault());
  }

  attach(host: ComposerHost): () => void {
    if ("registerSlot" in host && typeof host.registerSlot === "function") {
      return this.mountIntoHost(host as ExtensionHostBridge);
    }
    this.host = host;
    return () => {
      this.disposeWave();
      if (this.host === host) this.host = null;
    };
  }

  /** Touch taps must never leave keyboard focus on an icon button. */
  private bindTouchFocusGuard(button: HTMLButtonElement) {
    const blur = () => {
      if (document.activeElement === button) button.blur();
    };
    const blurAfterTap = () => {
      window.setTimeout(blur, 0);
      window.setTimeout(blur, 80);
    };
    button.addEventListener(
      "pointerup",
      (e) => {
        if (e.pointerType === "touch") blurAfterTap();
      },
      true,
    );
    button.addEventListener("pointercancel", blurAfterTap, true);
    button.addEventListener("touchend", blurAfterTap, {
      passive: true,
      capture: true,
    });
    button.addEventListener("touchcancel", blurAfterTap, {
      passive: true,
      capture: true,
    });
    button.addEventListener("click", blurAfterTap, true);
  }

  private syncButtonUi() {
    const mic = this.micBtn;
    if (mic) {
      mic.classList.toggle("is-starting", this.phase === "starting");
      mic.classList.toggle("is-recording", this.phase === "recording");
      mic.classList.toggle(
        "is-busy",
        this.phase === "transcribing" || this.phase === "polishing",
      );
      const label =
        this.phase === "starting"
          ? tr("正在开启麦克风…", "Opening microphone…")
          : this.phase === "recording"
            ? this.recordingMode === "space"
              ? tr(
                  "正在录音，松开结束，上滑取消",
                  "Recording — release to finish, slide up to cancel",
                )
              : tr(
                  "正在录音，再次点按结束并转文字",
                  "Recording — tap again to stop and transcribe",
                )
            : this.phase === "transcribing"
              ? tr("正在识别语音…", "Transcribing…")
              : tr(
                  "点按开始录音，再次点按结束并转文字（桌面端也可长按空格键 300ms）",
                  "Tap to record, tap again to stop and transcribe (or hold Space >300ms)",
                );
      mic.setAttribute("aria-label", label);
    }
    if (this.polishBtn) {
      this.polishBtn.disabled = this.phase !== "idle";
      this.polishBtn.classList.toggle("is-busy", this.phase === "polishing");
      this.polishBtn.classList.toggle(
        "is-polishing",
        this.phase === "polishing",
      );
    }
  }

  private isHeld(source: HoldSource): boolean {
    return source === "pointer" ? this.pointerHeld : this.spaceHeld;
  }

  private clearTimers() {
    if (this.holdTimer !== null) {
      window.clearTimeout(this.holdTimer);
      this.holdTimer = null;
    }
    this.stopStageTimer();
  }

  private stopTracks(stream?: MediaStream | null) {
    const target = stream ?? this.stream;
    if (!target) return;
    for (const track of target.getTracks()) {
      try {
        track.stop();
      } catch {
        /* ignore */
      }
    }
    if (this.stream === target) this.stream = null;
  }

  private resetToIdle() {
    this.clearTimers();
    this.stopWave();
    this.stopTracks();
    this.hideCancelTrace();
    this.recorder = null;
    this.chunks = [];
    this.phase = "idle";
    this.recordingMode = null;
    this.spaceHeld = false;
    this.pointerHeld = false;
    this.pointerId = null;
    this.pointerStartY = null;
    this.holdTriggered = false;
    this.holdTarget = null;
    this.resetSpaceTracking();
    this.syncButtonUi();
  }

  private onKeyDown = (e: KeyboardEvent) => {
    if (e.code !== "Space" || isComposingEvent(e)) return;
    if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
    if (e.repeat) {
      // Once the 300ms hold timer fired, OS key-repeat events for Space must
      // never type into the textarea or scroll the page.
      if (this.spaceHeld && this.holdTriggered) {
        e.preventDefault();
        e.stopImmediatePropagation();
      }
      return;
    }
    if (this.spaceHeld) return;
    if (this.phase !== "idle") return;
    if (this.host?.isMobile()) return;
    if (document.querySelector("dialog[open], .dialog-card")) return;
    if (isInteractiveSpaceTarget(e.target)) return;
    // Only intercept Space for push-to-talk on text inputs (e.g. the composer
    // textarea or a non-interactive surface), not buttons/selects (where Space
    // activates the focused control) or non-editable form fields.
    if (
      e.target instanceof HTMLElement &&
      (e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLSelectElement) &&
      !isSpaceEditableTarget(e.target)
    ) {
      return;
    }

    this.ensureWaveAudioContext();
    this.spaceHeld = true;
    this.holdTriggered = false;
    this.holdTarget = e.target;
    // Do NOT preventDefault on initial keydown: if released within <=300ms we
    // keep the native space insertion untouched. Only when the 300ms timer
    // fires do we strip that single space and start recording.
    this.holdTimer = window.setTimeout(() => {
      this.holdTimer = null;
      if (!this.spaceHeld || this.phase !== "idle") return;
      this.holdTriggered = true;
      const el = isSpaceEditableTarget(this.holdTarget)
        ? (this.holdTarget as HTMLInputElement | HTMLTextAreaElement)
        : this.currentTextarea();
      if (el && el.isConnected) {
        // Remove the space inserted by this keydown. Prefer `inputType` tracking
        // recorded on `beforeinput` so we never strip a pre-existing space if
        // the browser inserted nothing (e.g. preventDefault by a host handler).
        const caretBeforeInput = this.spaceInputBeforeStart;
        const start =
          typeof el.selectionStart === "number"
            ? el.selectionStart
            : el.value.length;
        const end =
          typeof el.selectionEnd === "number" ? el.selectionEnd : start;
        let stripPos = -1;
        if (this.spaceWasInserted && start === end) {
          // Caret sits right after the inserted space.
          if (start >= 1 && el.value[start - 1] === " ") stripPos = start - 1;
          // Or selection/caret jumped elsewhere: find insertion position if still there.
          else if (
            caretBeforeInput !== null &&
            el.value[caretBeforeInput] === " "
          )
            stripPos = caretBeforeInput;
        } else if (
          caretBeforeInput !== null &&
          start !== end &&
          el.value[caretBeforeInput] === " "
        ) {
          // Selection case: input replaced selection [beforeStart, beforeEnd).
          stripPos = caretBeforeInput;
        }
        if (stripPos >= 0) {
          // Compute the value before the space keydown.
          let next: string;
          let nextCaret: number;
          if (
            this.spaceInputReplacedEnd !== null &&
            caretBeforeInput !== null
          ) {
            next =
              el.value.slice(0, caretBeforeInput) +
              this.spaceOriginalSelectedText +
              el.value.slice(stripPos + 1);
            nextCaret =
              caretBeforeInput + this.spaceOriginalSelectedText.length;
          } else {
            next = el.value.slice(0, stripPos) + el.value.slice(stripPos + 1);
            nextCaret = caretBeforeInput ?? stripPos;
          }
          const proto =
            el instanceof HTMLInputElement
              ? HTMLInputElement.prototype
              : HTMLTextAreaElement.prototype;
          const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
          try {
            if (setter) setter.call(el, next);
            else el.value = next;
            el.dispatchEvent(new Event("input", { bubbles: true }));
          } catch {
            el.value = next;
            el.dispatchEvent(new Event("input", { bubbles: true }));
          }
          // Restore selection AFTER setting value + input event: React's controlled
          // value tracker re-applies selection to the end on `input` if selection
          // was not already set (Chrome default), so set it synchronously and on
          // the next frame after React flushes.
          const applyCaret = () => {
            try {
              el.setSelectionRange(nextCaret, nextCaret);
            } catch {
              /* ignore */
            }
          };
          applyCaret();
          requestAnimationFrame(applyCaret);
          window.setTimeout(applyCaret, 30);
        }
      }
      this.resetSpaceTracking();
      void this.startRecording("key");
    }, HOLD_MS);
  };

  private onBeforeInput = (e: InputEvent) => {
    if (!this.spaceHeld) return;
    // Record what the browser is about to insert on the initial keydown so
    // long-press cleanup is exact (including replacing a selection).
    if (
      !this.holdTriggered &&
      (e.inputType === "insertSpace" ||
        (e.inputType === "insertText" && e.data === " "))
    ) {
      const el =
        e.target instanceof HTMLTextAreaElement ||
        e.target instanceof HTMLInputElement
          ? e.target
          : null;
      if (el) {
        this.spaceWasInserted = true;
        this.spaceInputBeforeStart =
          typeof el.selectionStart === "number" ? el.selectionStart : null;
        this.spaceInputReplacedEnd =
          typeof el.selectionEnd === "number" ? el.selectionEnd : null;
        this.spaceOriginalSelectedText =
          this.spaceInputBeforeStart !== null &&
          this.spaceInputReplacedEnd !== null
            ? el.value.slice(
                this.spaceInputBeforeStart,
                this.spaceInputReplacedEnd,
              )
            : "";
      }
      return;
    }
    if (
      this.holdTriggered &&
      (e.inputType === "insertSpace" || e.inputType === "insertText")
    ) {
      e.preventDefault();
      e.stopImmediatePropagation();
    }
  };

  private resetSpaceTracking() {
    this.spaceWasInserted = false;
    this.spaceInputBeforeStart = null;
    this.spaceInputReplacedEnd = null;
    this.spaceOriginalSelectedText = "";
  }

  private onKeyPress = (e: KeyboardEvent) => {
    if (!this.spaceHeld || !this.holdTriggered) return;
    if (e.code === "Space" || e.key === " ") {
      e.preventDefault();
      e.stopImmediatePropagation();
    }
  };

  private onKeyUp = (e: KeyboardEvent) => {
    if (e.code !== "Space") return;
    const wasHeld = this.spaceHeld;
    const wasTriggered = this.holdTriggered;
    this.spaceHeld = false;
    this.holdTriggered = false;
    this.holdTarget = null;
    this.resetSpaceTracking();
    if (this.holdTimer !== null) {
      // Short press (<= HOLD_MS): leave native space input intact and release
      // the prewarmed AudioContext if recording never started.
      window.clearTimeout(this.holdTimer);
      this.holdTimer = null;
      if (this.phase !== "recording" && this.waveCtx?.state === "running") {
        void Promise.resolve(this.waveCtx.suspend?.()).catch(() => {});
      }
      return;
    }
    if (wasHeld && wasTriggered) {
      e.preventDefault();
      e.stopImmediatePropagation();
      // Also swallow the compatibility click a button would emit on keyup.
      this.suppressNextClick();
      if (this.recordingMode === "space") this.releaseRecording("key");
    }
  };

  private suppressNextClick() {
    const swallow = (ev: Event) => {
      ev.preventDefault();
      ev.stopImmediatePropagation();
    };
    window.addEventListener("click", swallow, true);
    window.setTimeout(
      () => window.removeEventListener("click", swallow, true),
      120,
    );
  }

  private onWindowBlur = () => {
    // On mobile WebViews, the OS permission dialog fires window blur!
    // Do NOT cancel an active "starting" attempt on window blur while a
    // permission prompt might be open; instead, leave it to resolve and be
    // handled by the "released before permission granted" check.
    if (this.phase === "starting") return;
    this.spaceHeld = false;
    this.pointerHeld = false;
    this.pointerId = null;
    this.pointerStartY = null;
    this.holdTriggered = false;
    this.holdTarget = null;
    this.resetSpaceTracking();
    this.hideCancelTrace();
    if (this.holdTimer !== null) {
      window.clearTimeout(this.holdTimer);
      this.holdTimer = null;
    }
    // Tap-to-record keeps running when the window loses focus; only the
    // Space push-to-talk gesture depends on the held key.
    if (this.phase === "recording" && this.recordingMode === "space") {
      this.finishRecordingAttempt(true);
    }
  };

  private onVisibilityChange = () => {
    if (document.visibilityState !== "hidden") return;
    if (this.phase === "starting") return;
    if (this.phase === "recording" && this.recordingMode === "space") {
      this.pointerHeld = false;
      this.spaceHeld = false;
      this.holdTriggered = false;
      this.hideCancelTrace();
      this.finishRecordingAttempt(true);
    }
  };

  /**
   * Create/resume AudioContext synchronously inside a user gesture (pointerdown
   * or keydown) so mobile WebViews / Safari do not leave it in "suspended"
   * state after the async getUserMedia() prompt resolves.
   */
  private ensureWaveAudioContext(): AudioContext | null {
    const AudioCtx =
      window.AudioContext ??
      (window as unknown as { webkitAudioContext?: typeof AudioContext })
        .webkitAudioContext;
    if (!AudioCtx) return null;
    try {
      if (!this.waveCtx || this.waveCtx.state === "closed") {
        this.waveCtx = new AudioCtx();
      }
      if (this.waveCtx.state !== "running" && this.waveCtx.resume) {
        void this.waveCtx.resume().catch(() => {});
      }
      return this.waveCtx;
    } catch {
      return null;
    }
  }

  private startWave(stream: MediaStream) {
    this.stopWaveSource();
    const ctx = this.ensureWaveAudioContext();
    if (!ctx) {
      this.useStaticWave();
      return;
    }
    try {
      const source = ctx.createMediaStreamSource(stream);
      const analyser = ctx.createAnalyser();
      // 1024 samples @48kHz ≈ 21ms window: covers a full vocal period so RMS
      // is steady within a syllable yet tracks speech amplitude in real time.
      analyser.fftSize = 1024;
      analyser.smoothingTimeConstant = 0;
      source.connect(analyser);
      this.waveSource = source;
      this.waveAnalyser = analyser;
      this.waveSamples = new Float32Array(analyser.fftSize);
      this.waveBarLevels.fill(0);
      this.waveLastTickAt = performance.now();
      this.waveStartedAt = Date.now();
      this.waveState = "starting";
      this.micBtn?.setAttribute("data-wave-state", "starting");
      void ctx.resume?.().catch(() => {});

      const levelToUnit = (rms: number) => {
        const db = 20 * Math.log10(Math.max(rms, 1e-6));
        return Math.max(
          0,
          Math.min(1, (db - WAVE_DB_FLOOR) / (WAVE_DB_CEIL - WAVE_DB_FLOOR)),
        );
      };
      const smooth = (current: number, target: number, dtMs: number) => {
        const tau = target > current ? WAVE_ATTACK_MS : WAVE_RELEASE_MS;
        const alpha = 1 - Math.exp(-dtMs / tau);
        return current + (target - current) * alpha;
      };

      const tick = (now: number) => {
        const analyserNow = this.waveAnalyser;
        const samples = this.waveSamples;
        if (!analyserNow || !samples || !this.waveCtx) return;
        const dtMs = Math.min(80, Math.max(1, now - this.waveLastTickAt));
        this.waveLastTickAt = now;

        // Context suspended by browser policy: keep trying to resume inside
        // active gestures; fall back to a static wave if never unlocked.
        if (this.waveCtx.state === "suspended") {
          if (Date.now() - this.waveStartedAt >= WAVE_SUSPEND_FALLBACK_MS) {
            this.useStaticWave();
            return;
          }
          this.waveRaf = window.requestAnimationFrame(tick);
          return;
        }

        analyserNow.getFloatTimeDomainData(samples);
        const sliceLen = Math.floor(samples.length / WAVE_BAR_COUNT);
        let totalSq = 0;
        for (let i = 0; i < samples.length; i++) {
          const v = samples[i] ?? 0;
          totalSq += v * v;
        }
        const overallLevel = levelToUnit(Math.sqrt(totalSq / samples.length));
        for (let b = 0; b < WAVE_BAR_COUNT; b++) {
          let sliceSq = 0;
          const base = b * sliceLen;
          for (let j = 0; j < sliceLen; j++) {
            const v = samples[base + j] ?? 0;
            sliceSq += v * v;
          }
          const sliceLevel = levelToUnit(Math.sqrt(sliceSq / sliceLen));
          // Blend overall loudness (cohesive volume response) with the slice
          // envelope (organic per-bar movement) and fixed contour weights.
          const target =
            (0.65 * overallLevel + 0.35 * sliceLevel) *
            (WAVE_BAR_WEIGHTS[b] ?? 0.8);
          this.waveBarLevels[b] = smooth(
            this.waveBarLevels[b] ?? 0,
            target,
            dtMs,
          );
        }
        this.waveState = "live";
        this.paintWave(overallLevel);
        this.waveRaf = window.requestAnimationFrame(tick);
      };
      this.waveRaf = window.requestAnimationFrame(tick);
    } catch {
      this.useStaticWave();
    }
    this.paintWave(0);
  }

  private useStaticWave() {
    if (this.waveRaf !== null) {
      window.cancelAnimationFrame(this.waveRaf);
      this.waveRaf = null;
    }
    this.waveState = "static";
    this.micBtn?.setAttribute("data-wave-state", "static");
    const bars = this.micBtn?.querySelectorAll<HTMLElement>(".vi-mic-wave i");
    bars?.forEach((bar, i) => {
      bar.style.height = `${STATIC_WAVE_HEIGHTS_PX[i] ?? 10}px`;
    });
    this.micBtn?.setAttribute("data-wave-level", "0.000");
  }

  private paintWave(overallLevel: number) {
    const bars = this.micBtn?.querySelectorAll<HTMLElement>(".vi-mic-wave i");
    if (bars?.length) {
      bars.forEach((bar, index) => {
        const lvl = this.waveBarLevels[index] ?? overallLevel;
        const height = WAVE_MIN_PX + (WAVE_MAX_PX - WAVE_MIN_PX) * lvl;
        bar.style.height = `${Math.max(WAVE_MIN_PX, height).toFixed(2)}px`;
      });
    }
    this.micBtn?.setAttribute("data-wave-level", overallLevel.toFixed(3));
    if (this.waveState !== "idle") {
      this.micBtn?.setAttribute("data-wave-state", this.waveState);
    }
  }

  private stopWaveSource() {
    try {
      this.waveSource?.disconnect();
    } catch {
      /* ignore */
    }
    this.waveSource = null;
    this.waveAnalyser = null;
    this.waveSamples = null;
  }

  private stopWave() {
    if (this.waveRaf !== null) {
      window.cancelAnimationFrame(this.waveRaf);
      this.waveRaf = null;
    }
    this.stopWaveSource();
    this.waveBarLevels.fill(0);
    this.waveState = "idle";
    this.micBtn?.removeAttribute("data-wave-state");
    this.micBtn?.setAttribute("data-wave-level", "0.000");
    const bars = this.micBtn?.querySelectorAll<HTMLElement>(".vi-mic-wave i");
    bars?.forEach((bar) => {
      bar.style.height = `${WAVE_MIN_PX}px`;
    });
  }

  /** Close the pooled AudioContext only when the plugin unregisters. */
  private disposeWave() {
    this.stopWave();
    const ctx = this.waveCtx;
    this.waveCtx = null;
    if (ctx && ctx.state !== "closed") {
      try {
        void Promise.resolve(ctx.close?.()).catch(() => {});
      } catch {
        /* ignore */
      }
    }
  }

  private releaseRecording(source: HoldSource) {
    if (source === "pointer") this.pointerHeld = false;
    else this.spaceHeld = false;
    if (this.phase !== "recording") {
      // Still waiting on getUserMedia: the resolver checks isHeld(source) when
      // the stream arrives and closes it cleanly if the finger is gone.
      return;
    }
    // Only Space push-to-talk stops on release; tap mode stops on the next tap.
    if (source === "key" && this.recordingMode !== "space") return;
    this.finishRecordingAttempt(true);
  }

  private async startRecording(source: HoldSource) {
    if (this.phase !== "idle") {
      if (this.phase === "transcribing") {
        this.notify(
          tr(
            "正在识别上一段语音，请稍候…",
            "Still transcribing the previous recording…",
          ),
          "info",
          2000,
          false,
          this.toastStage !== null,
        );
      }
      return;
    }
    if (this.host?.isDisabled()) return;

    if (
      !navigator.mediaDevices?.getUserMedia ||
      typeof MediaRecorder === "undefined"
    ) {
      this.notify(
        tr(
          "当前浏览器不支持录音（需 HTTPS 且浏览器支持 MediaRecorder）",
          "Recording unavailable (requires HTTPS and MediaRecorder)",
        ),
        "error",
        6000,
        true,
      );
      return;
    }

    const token = ++this.attempt;
    this.phase = "starting";
    this.recordingMode = source === "key" ? "space" : "toggle";
    this.chunks = [];
    this.startStageTimer("starting");
    this.syncButtonUi();

    let stream: MediaStream;
    try {
      stream = await openMicStream();
    } catch (error) {
      if (token !== this.attempt) return;
      this.stopStageTimer();
      this.resetToIdle();
      const errName = (error as { name?: string })?.name || "";
      const msg =
        errName === "NotAllowedError" || errName === "PermissionDeniedError"
          ? tr(
              "麦克风权限被拒绝。请在系统/浏览器设置中允许本网站和 App 的麦克风权限后再试。",
              "Microphone permission denied. Allow microphone access in system/browser settings and try again.",
            )
          : errName === "NotFoundError" || errName === "DevicesNotFoundError"
            ? tr("未找到可用的麦克风设备。", "No microphone device found.")
            : errName === "NotReadableError"
              ? tr(
                  "无法读取麦克风音频（可能被其他通话/录音应用占用，或容器音频路由受限）。请关闭其他占用麦克风的应用后重试。",
                  "Microphone audio could not be read (busy or blocked by another app/container). Close other apps using the microphone and retry.",
                )
              : tr(
                  `无法打开麦克风：${String(error)}`,
                  `Cannot open microphone: ${String(error)}`,
                );
      this.notify(msg, "error", 6500, true);
      return;
    }

    // Stale attempt (already cancelled/restarted) or finger already released
    // while the permission dialog was on screen: never leave a ghost recording.
    const stale = token !== this.attempt || this.phase !== "starting";
    if (stale) {
      this.stopTracks(stream);
      return;
    }
    // Space push-to-talk requires the key to still be held. A mic tap is a
    // toggle: releasing the finger while the permission prompt is open still
    // starts recording, and the next tap stops it.
    if (source === "key" && !this.isHeld(source)) {
      this.stopTracks(stream);
      this.resetToIdle();
      this.notify(
        tr(
          "麦克风已就绪，请重新长按空格键说话（松开即转文字）",
          "Microphone ready — hold Space again to dictate",
        ),
        "ok",
        6500,
      );
      return;
    }

    this.stream = stream;
    const mimeType = pickMime();
    let recorder: MediaRecorder;
    try {
      recorder = mimeType
        ? new MediaRecorder(stream, { mimeType })
        : new MediaRecorder(stream);
    } catch (error) {
      this.stopTracks(stream);
      this.resetToIdle();
      this.notify(
        tr(
          `无法启动录音器：${String(error)}`,
          `Cannot start recorder: ${String(error)}`,
        ),
        "error",
        6000,
        true,
      );
      return;
    }

    const effectiveMime = recorder.mimeType || mimeType || "audio/webm";
    this.recorder = recorder;
    this.chunks = [];
    this.recordStartedAt = Date.now();
    this.startWave(stream);

    recorder.ondataavailable = (ev) => {
      if (ev.data && ev.data.size > 0) this.chunks.push(ev.data);
    };
    recorder.onerror = (ev) => {
      console.error("[web-voice] MediaRecorder error", ev);
      if (this.phase === "recording") {
        this.notify(
          tr("录音过程出错，请重试", "Recording error, please try again"),
          "error",
          5000,
          true,
        );
        this.resetToIdle();
      }
    };
    recorder.onstop = () => {
      const elapsed = Date.now() - this.recordStartedAt;
      const blob = new Blob(this.chunks, { type: effectiveMime.split(";")[0] });
      this.chunks = [];
      this.stopTracks();
      if (this.phase !== "transcribing") {
        this.resetToIdle();
        return;
      }
      if (elapsed < MIN_RECORD_MS || blob.size < 1200) {
        this.resetToIdle();
        this.notify(
          tr(
            "录音时间太短或没有声音，请点按录音并正常说话至少半秒后再点按结束",
            "Recording too short or silent — tap to record, speak for at least half a second, then tap again to stop",
          ),
          "error",
          5000,
          true,
        );
        return;
      }
      void this.transcribe(blob, effectiveMime);
    };

    try {
      // Request timeslices so dataavailable flushes regularly even if the page
      // is briefly backgrounded during a long recording.
      recorder.start(200);
    } catch (error) {
      this.stopTracks(stream);
      this.resetToIdle();
      this.notify(
        tr(
          `录音启动失败：${String(error)}`,
          `Failed to start recording: ${String(error)}`,
        ),
        "error",
        5000,
        true,
      );
      return;
    }

    this.phase = "recording";
    this.startStageTimer("recording");
    this.syncButtonUi();
  }

  private finishRecordingAttempt(userStopped: boolean) {
    if (this.phase !== "recording") return;
    this.clearTimers();
    this.stopWave();
    this.phase = "transcribing";
    this.startStageTimer("transcribing");
    this.syncButtonUi();
    try {
      if (this.recorder && this.recorder.state !== "inactive") {
        if (userStopped) {
          try {
            this.recorder.requestData();
          } catch {
            /* ignore */
          }
        }
        this.recorder.stop();
      } else {
        // Fallback if recorder state was already inactive without firing onstop.
        window.setTimeout(() => {
          if (this.phase === "transcribing") this.resetToIdle();
        }, 500);
      }
    } catch {
      this.resetToIdle();
    }
  }

  private currentTextarea(): HTMLTextAreaElement | null {
    try {
      const fromHost = this.host?.getElement?.();
      if (fromHost && fromHost.isConnected) return fromHost;
    } catch {
      /* fall through to live DOM */
    }
    const el =
      document.querySelector<HTMLTextAreaElement>(".composer textarea");
    return el && el.isConnected ? el : null;
  }

  /**
   * Insert text at the caret into the live composer. Writes via the native
   * HTMLTextAreaElement value setter + input event so React's onChange picks it
   * up immediately (works even when the host bridge's sessionId is stale), and
   * only relies on host.setDraft when it actually updates the live value.
   * Never calls focus(): on mobile, focusing the textarea would pop up the soft
   * keyboard even when the user only tapped the voice or polish button.
   */
  private insertAtCaret(
    text: string,
    explicitEl?: HTMLTextAreaElement,
    moveCaret = true,
  ): boolean {
    const el =
      explicitEl && explicitEl.isConnected
        ? explicitEl
        : this.currentTextarea();
    if (!el) return false;
    const start =
      typeof el.selectionStart === "number"
        ? el.selectionStart
        : el.value.length;
    const end = typeof el.selectionEnd === "number" ? el.selectionEnd : start;
    const before = el.value.slice(0, start);
    const after = el.value.slice(end);
    const needsLeadingSpace =
      text.trim().length > 0 && before.length > 0 && !/\s$/.test(before);
    const insertion = needsLeadingSpace ? ` ${text}` : text;
    const next = before + insertion + after;
    const nextCaret = before.length + insertion.length;

    const nativeSetter = Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )?.set;
    try {
      if (nativeSetter) nativeSetter.call(el, next);
      else el.value = next;
      el.dispatchEvent(new Event("input", { bubbles: true }));
    } catch {
      el.value = next;
      el.dispatchEvent(new Event("input", { bubbles: true }));
    }

    if (moveCaret) {
      requestAnimationFrame(() => {
        const live = this.currentTextarea() ?? el;
        try {
          // setSelectionRange positions the caret without focusing, so the
          // mobile soft keyboard stays closed until the user taps the composer.
          live.setSelectionRange(nextCaret, nextCaret);
        } catch {
          /* ignore */
        }
      });
    }
    return true;
  }

  private friendlyError(raw: string): string {
    if (
      /Unsupported audio format|expected 16-bit PCM WAV|Ogg Opus/i.test(raw)
    ) {
      return tr(
        "录音格式不受当前语音识别服务支持（需要 16-bit PCM WAV 或 Ogg Opus）。请刷新页面重试，或点设置图标检查识别接口。",
        "The STT service rejected the audio format (needs 16-bit PCM WAV or Ogg Opus). Refresh and retry, or check the STT settings.",
      );
    }
    if (/\b413\b|too large|exceeds.*8 MiB|payload too large/i.test(raw)) {
      return tr(
        "录音文件过大（DeepSeek 语音识别通常限制 8 MiB / 120 秒），请缩短录音后重试",
        "Recording is too large (DeepSeek ASR typically limits 8 MiB / 120 seconds) — shorten it and retry",
      );
    }
    if (/\b408\b|\b504\b|120 seconds|duration.*limit/i.test(raw)) {
      return tr(
        "录音过长或识别超时（DeepSeek 语音识别限制单段 120 秒），请缩短录音后重试",
        "Recording is too long or recognition timed out (DeepSeek ASR limits a request to 120 seconds) — shorten it and retry",
      );
    }
    if (/DECODE_ERROR|InvalidParameter|format|decode/i.test(raw)) {
      return tr(
        "录音格式无法识别或录音太短。请按住按钮正常说话至少 1 秒后再松开。",
        "Audio could not be decoded or was too short. Hold and speak for at least 1 second.",
      );
    }
    if (/InvalidApiKey|401|Unauthorized/i.test(raw)) {
      return tr(
        "语音识别 API Key 无效，请点设置图标检查设置",
        "Invalid STT API key — check the settings icon",
      );
    }
    if (/ModelNotFound|model_not_found|Model not exist/i.test(raw)) {
      return tr(
        "语音识别模型名不存在，请点设置图标检查模型名",
        "STT model not found — check model name in the settings icon",
      );
    }
    if (/not_found_error|404 Not Found|\(404\b/i.test(raw)) {
      return tr(
        "语音识别接口地址不存在（404），请点设置图标检查 Base URL 与模型配置",
        "STT endpoint not found (404) — check Base URL and model in the settings icon",
      );
    }
    if (/failed to fetch|networkerror|load failed/i.test(raw)) {
      return tr(
        "网络连接中断，请检查网络或刷新页面后重试",
        "Network connection interrupted — check your connection and retry",
      );
    }
    return tr(`语音识别失败：${raw}`, `Transcription failed: ${raw}`);
  }

  private async transcribe(blob: Blob, recorderMime: string) {
    this.phase = "transcribing";
    this.startStageTimer("transcribing");
    this.syncButtonUi();
    try {
      // Browser MediaRecorder emits WebM/Opus (Chromium) or MP4/AAC (Safari),
      // which DeepSeek ASR rejects. Only WAV-only endpoints get a 16 kHz mono
      // 16-bit PCM WAV conversion; DashScope/OpenAI-compatible endpoints keep
      // the compact original recording so long recordings stay small. If an
      // unknown endpoint rejects the container, retry once with WAV.
      const sendToStt = async (useWav: boolean) => {
        let upload = blob;
        let mimeType = recorderMime || blob.type || "audio/webm";
        if (useWav) {
          const wav = await convertBlobToWav(blob);
          if (!wav) {
            throw new Error(
              "Unsupported audio format: could not encode 16-bit PCM WAV",
            );
          }
          upload = wav;
          mimeType = "audio/wav";
        }
        const audio = await blobToBase64(upload);
        return apiRequest<{
          ok: boolean;
          text?: string;
          error?: string;
        }>("/stt", { audio, mimeType });
      };
      let result: { ok: boolean; text?: string; error?: string };
      try {
        result = await sendToStt(isDeepSeekSttEndpoint(this.config?.stt));
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        if (
          !/Unsupported audio format|expected 16-bit PCM WAV|Ogg Opus/i.test(
            message,
          )
        ) {
          throw error;
        }
        result = await sendToStt(true);
      }
      const text = (result.text || "").trim();
      if (!text) {
        this.resetToIdle();
        this.notify(
          tr(
            "没有识别到语音内容，请靠近麦克风大声一点再试",
            "No speech recognized — speak closer to the microphone",
          ),
          "info",
          5000,
          true,
        );
        return;
      }
      const el = this.currentTextarea();
      const inserted = el ? this.insertAtCaret(text, el) : false;
      if (!inserted) {
        // Fallback to host bridge if no textarea is mounted yet.
        try {
          const cur = this.host?.getDraft() ?? "";
          this.host?.setDraft((cur ? `${cur} ` : "") + text);
        } catch {
          /* ignore */
        }
      }
      this.resetToIdle();
      this.notify(
        tr("已识别并填入输入框", "Inserted transcript into composer"),
        "ok",
        2200,
      );
    } catch (error) {
      this.resetToIdle();
      const raw = error instanceof Error ? error.message : String(error);
      this.notify(this.friendlyError(raw), "error", 7000, true);
    }
  }

  private async polish() {
    if (this.phase !== "idle") return;
    const el = this.currentTextarea();
    const current = el?.value ?? this.host?.getDraft() ?? "";
    if (!current.trim()) {
      this.notify(
        tr("输入框为空，无需润色", "The composer is empty"),
        "info",
        3000,
      );
      return;
    }
    this.phase = "polishing";
    this.startStageTimer("polishing");
    this.syncButtonUi();
    try {
      const result = await apiRequest<{
        ok: boolean;
        text?: string;
        error?: string;
      }>("/polish", {
        text: current,
      });
      const polished = (result.text || "").trim();
      if (!polished) throw new Error("empty polish result");
      const target = this.currentTextarea();
      if (target) {
        const setter = Object.getOwnPropertyDescriptor(
          HTMLTextAreaElement.prototype,
          "value",
        )?.set;
        if (setter) setter.call(target, polished);
        else target.value = polished;
        target.dispatchEvent(new Event("input", { bubbles: true }));
        // Position the caret without focus(): applying a polished prompt must
        // not raise the mobile soft keyboard.
        target.setSelectionRange(polished.length, polished.length);
      }
      this.resetToIdle();
      this.notify(tr("润色完成", "Prompt polished"), "ok", 2200);
    } catch (error) {
      this.resetToIdle();
      this.notify(
        tr(`润色失败：${String(error)}`, `Polish failed: ${String(error)}`),
        "error",
        6000,
        true,
      );
    }
  }

  /** Rendered inside the host Extensions dialog; the host owns the modal,
   *  title, focus and layout. The plugin only fills its form container. */
  private renderSettings(container: HTMLElement): () => void {
    const form = document.createElement("div");
    form.className = "vi-settings-form";
    form.innerHTML = `
  <div class="vi-error"></div>
  <div class="vi-settings-section">
    <h4>${tr("语音识别 STT（OpenAI 兼容 / DashScope / DeepSeek ASR）", "Speech to Text (OpenAI-compatible, DashScope or DeepSeek ASR)")}</h4>
    <div class="vi-row"><label>Base URL</label><input data-field="stt.baseUrl" placeholder="https://dashscope.aliyuncs.com/compatible-mode/v1"/></div>
    <div class="vi-row"><label>Model</label><input data-field="stt.model" placeholder="qwen-audio-3.1-asr-flash"/></div>
    <div class="vi-row"><label data-key-label>API Key</label><input data-field="stt.apiKey" type="password" placeholder="sk-..."/></div>
    <div class="vi-row"><label>${tr("语言提示（可选，如 zh / en）", "Language hint (optional: zh / en)")}</label><input data-field="language"/></div>
  </div>
  <div class="vi-settings-section">
    <h4>${tr("提示词润色（OpenAI 兼容 Chat Completions）", "Prompt Polish (OpenAI-compatible)")}</h4>
    <div class="vi-row"><label>${tr("快捷预设", "Preset")}</label><select data-field="preset"><option value="">${tr("自定义 / 保持当前", "Custom / keep current")}</option></select></div>
    <div class="vi-row"><label>Base URL</label><input data-field="polish.baseUrl" placeholder="https://dashscope.aliyuncs.com/compatible-mode/v1"/></div>
    <div class="vi-row"><label>Model</label><input data-field="polish.model" placeholder="qwen-plus"/></div>
    <div class="vi-row"><label data-key-label>API Key</label><input data-field="polish.apiKey" type="password" placeholder="sk-..."/></div>
    <div class="vi-row"><label>${tr("润色指令", "Polish instruction")}</label><textarea data-field="polishPrompt"></textarea></div>
  </div>
  <div class="vi-note">${tr("配置保存在主机 ~/.rpi/agent/voice-input.json；支持通义千问、DeepSeek、OpenAI 及任意兼容接口。", "Saved on the host at ~/.rpi/agent/voice-input.json. Supports Qwen, DeepSeek, OpenAI and any compatible endpoint.")}</div>
  <div class="vi-actions"><button type="button" class="vi-btn vi-save">${tr("保存", "Save")}</button></div>`;
    container.appendChild(form);
    const field = (name: string) =>
      form.querySelector<
        HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement
      >(`[data-field="${name}"]`);
    const fill = () => {
      const cfg = this.config;
      if (!cfg) return;
      const set = (name: string, value: string) => {
        const el = field(name);
        if (el) el.value = value;
      };
      set("stt.baseUrl", cfg.stt.baseUrl);
      set("stt.model", cfg.stt.model);
      set("language", cfg.language);
      set("polish.baseUrl", cfg.polish.baseUrl);
      set("polish.model", cfg.polish.model);
      set("polishPrompt", cfg.polishPrompt);
    };
    if (this.config) fill();
    else void this.loadConfig().then(fill);
    const sttKey = field("stt.apiKey") as HTMLInputElement | null;
    const polishKey = field("polish.apiKey") as HTMLInputElement | null;
    if (sttKey && this.config?.stt.hasApiKey) {
      sttKey.placeholder = "••••••••";
      const label = sttKey
        .closest(".vi-row")
        ?.querySelector<HTMLElement>("[data-key-label]");
      if (label)
        label.textContent = `API Key${tr("（已保存，留空保持不变）", " (saved; leave empty to keep)")}`;
    }
    if (polishKey && this.config?.polish.hasApiKey) {
      polishKey.placeholder = "••••••••";
      const label = polishKey
        .closest(".vi-row")
        ?.querySelector<HTMLElement>("[data-key-label]");
      if (label)
        label.textContent = `API Key${tr("（已保存，留空保持不变）", " (saved; leave empty to keep)")}`;
    }
    const preset = field("preset") as HTMLSelectElement | null;
    if (preset && this.config) {
      for (const item of this.config.presets) {
        const option = document.createElement("option");
        option.value = item.id;
        option.textContent = item.label;
        preset.appendChild(option);
      }
    }
    preset?.addEventListener("change", () => {
      const cfg = this.config;
      if (!cfg) return;
      const chosen = cfg.presets.find((p) => p.id === preset.value);
      if (!chosen) return;
      const set = (name: string, value: string) => {
        const el = field(name);
        if (el) el.value = value;
      };
      set("polish.baseUrl", chosen.baseUrl);
      set("polish.model", chosen.model);
      set(
        "stt.baseUrl",
        chosen.id === "openai"
          ? "https://api.openai.com/v1"
          : chosen.id === "deepseek"
            ? "https://api.deepseek.com/v1"
            : chosen.baseUrl,
      );
      set(
        "stt.model",
        chosen.id === "openai"
          ? "whisper-1"
          : chosen.id === "qwen"
            ? "qwen-audio-3.1-asr-flash"
            : chosen.id === "deepseek"
              ? "deepseek-asr"
              : "paraformer-v2",
      );
    });
    form.querySelector(".vi-save")?.addEventListener("click", async () => {
      const errorEl = form.querySelector<HTMLElement>(".vi-error");
      if (errorEl) errorEl.textContent = "";
      const payload: Record<string, unknown> = {
        stt: {
          baseUrl: field("stt.baseUrl")?.value ?? "",
          model: field("stt.model")?.value ?? "",
        },
        polish: {
          baseUrl: field("polish.baseUrl")?.value ?? "",
          model: field("polish.model")?.value ?? "",
        },
        language: field("language")?.value ?? "",
        polishPrompt: field("polishPrompt")?.value ?? "",
      };
      const sttKeyValue = field("stt.apiKey")?.value ?? "";
      const polishKeyValue = field("polish.apiKey")?.value ?? "";
      if (sttKeyValue)
        (payload.stt as Record<string, unknown>).apiKey = sttKeyValue;
      if (polishKeyValue)
        (payload.polish as Record<string, unknown>).apiKey = polishKeyValue;
      try {
        const res = await apiRequest<{ ok: boolean; config?: PublicConfig }>(
          "/config",
          payload,
        );
        this.config = res.config ?? null;
        this.notify(
          tr("语音输入设置已保存", "Voice input settings saved"),
          "ok",
          3000,
        );
      } catch (error) {
        if (errorEl) errorEl.textContent = String(error);
      }
    });
    return () => {
      form.remove();
    };
  }
}

export function register(host: ExtensionHostBridge): () => void {
  const plugin = new VoiceInputPlugin();
  return plugin.attach(host);
}

function boot() {
  let plugin: VoiceInputPlugin | null = null;
  const register = (host: unknown) => {
    plugin ??= new VoiceInputPlugin();
    return plugin.attach(host as ComposerHost);
  };
  const registry = (window.__RPI_WEB_EXTENSIONS__ ??= {});
  registry["web-voice"] = { register };
}

boot();
