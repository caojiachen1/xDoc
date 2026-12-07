/**
 * useSettings — Manages all application settings state and persistence to SQLite.
 *
 * Covers: model path, score threshold, zoom mode, OCR config, font settings,
 * LLM settings, and their two-way sync with the Rust settings database.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { VENDOR_PRESETS, FONT_PRESETS, type LlmSettings } from "../components/SettingsDialog";
import type { ZoomMode } from "../types";

/** Result of the startup hardware probe (see `commands/env_check.rs`). */
export interface AcceleratorInfo {
  gpu_names: string[];
  nvidia_gpu: boolean;
  cuda: boolean;
  nvrtc: boolean;
  cuda_toolkit: string | null;
  cuda_download_url: string;
}

/** Shipped checkpoint, used until the user picks a file or the download runs. */
const DEFAULT_LAYOUT_MODEL_PATH = "model/PP-DocLayoutV4-f32.gguf";

export function useSettings(environmentReady: boolean) {
  // ── Model ────────────────────────────────────────────────────────
  // One engine, one model file: the native backend reads PP-DocLayout V3 and V4
  // in GGUF, safetensors or ONNX form and picks CUDA or CPU by itself.
  const [layoutModelPath, setLayoutModelPath] = useState(DEFAULT_LAYOUT_MODEL_PATH);
  const [layoutLoaded, setLayoutLoaded] = useState(false);
  // Guarantees exactly one startup load even when React remounts the effects.
  const startupLoadStarted = useRef(false);
  const [scoreThreshold, setScoreThreshold] = useState(0.5);
  const [pdfTextExtractionEnabled, setPdfTextExtractionEnabled] = useState(true);
  const [loading, setLoading] = useState(false);
  const [errorMessage, setErrorMessage] = useState("");
  // False until the initial DB read has completed. Persistence effects must
  // not run before hydration, otherwise default values overwrite stored ones.
  const [settingsHydrated, setSettingsHydrated] = useState(false);
  const persistReady = environmentReady && settingsHydrated;

  // ── Hardware probe ───────────────────────────────────────────────
  // Runs once at startup. `null` means "not known yet"; the UI treats that as
  // "no acceleration" and keeps the ORT CPU path armed.
  const [accelerator, setAccelerator] = useState<AcceleratorInfo | null>(null);
  // True once the probe answered (success or failure), so the initial model
  // load can wait for it instead of racing it.
  const [acceleratorSettled, setAcceleratorSettled] = useState(false);
  useEffect(() => {
    let alive = true;
    invoke<AcceleratorInfo>("check_accelerator")
      .then((info) => { if (alive) setAccelerator(info); })
      .catch(() => { if (alive) setAccelerator(null); })
      .finally(() => { if (alive) setAcceleratorSettled(true); });
    return () => { alive = false; };
  }, []);

  // The native Rust backends need all three: an NVIDIA adapter, a working
  // driver, and NVRTC from the CUDA toolkit. Anything less stays on ORT CPU.
  const nativeCudaReady =
    !!accelerator?.nvidia_gpu && accelerator.cuda && accelerator.nvrtc;

  // ── View ─────────────────────────────────────────────────────────
  const [zoomMode, setZoomMode] = useState<ZoomMode>("fit_page");

  // ── OCR settings ─────────────────────────────────────────────────
  const [ocrEnabled, setOcrEnabled] = useState(true);
  const [ocrModelPath, setOcrModelPath] = useState("");
  const [ocrModelId, setOcrModelId] = useState("glm-ocr");

  // Without an NVIDIA adapter the OCR engines (llama.cpp, ORT CUDA) drop to
  // CPU at minutes per page, so OCR starts disabled on such machines. An
  // explicit toggle wins: `ocr.userSet` records that the user made the call.
  useEffect(() => {
    if (!accelerator || !settingsHydrated) return;
    if (accelerator.nvidia_gpu) return;
    if (localStorage.getItem("xdoc.settings.ocr.userSet") === "true") return;
    setOcrEnabled(false);
    localStorage.setItem("xdoc.settings.ocr.enabled", "false");
  }, [accelerator, settingsHydrated]);

  // ── Search index mode ────────────────────────────────────────────
  const [searchIndexMode, setSearchIndexMode] = useState<"pdf" | "ocr">("pdf");

  // ── Font settings ────────────────────────────────────────────────
  const [textFontSize, setTextFontSize] = useState(12);
  const [aiFontSize, setAiFontSize] = useState(12);
  const [textFontFamily, setTextFontFamily] = useState(FONT_PRESETS[0].value);
  const [aiFontFamily, setAiFontFamily] = useState(FONT_PRESETS[0].value);

  // ── LLM settings ─────────────────────────────────────────────────
  const [llmSettings, setLlmSettings] = useState<LlmSettings>({
    vendor: "deepseek",
    vendorApiKeys: {},
    baseUrl: VENDOR_PRESETS.deepseek.baseUrl,
    model: VENDOR_PRESETS.deepseek.models[0],
  });

  // ── Model operations ─────────────────────────────────────────────
  const selectLayoutModel = useCallback(async () => {
    setErrorMessage("");
    const selected = await open({
      multiple: false,
      filters: [
        { name: "PP-DocLayout V3/V4 (gguf, safetensors, onnx)", extensions: ["gguf", "safetensors", "onnx"] },
      ],
    });
    if (selected && typeof selected === "string") {
      setLayoutModelPath(selected);
      try {
        setLoading(true);
        // The command replies with the absolute file it settled on, which is
        // what gets persisted, so the next start loads without any guessing.
        const loadedPath = await invoke<string>("load_v4_model", { modelPath: selected });
        setLayoutLoaded(true);
        setErrorMessage("");
        if (loadedPath) setLayoutModelPath(loadedPath);
      } catch (e) {
        setLayoutLoaded(false);
        setErrorMessage(`布局模型加载失败: ${String(e)}`);
      } finally {
        setLoading(false);
      }
    }
  }, []);

  const downloadLayoutModel = useCallback(async (): Promise<boolean> => {
    setErrorMessage("");
    try {
      setLoading(true);
      await invoke<string>("download_v4_model", { targetDir: "model" });
      const path = DEFAULT_LAYOUT_MODEL_PATH;
      setLayoutModelPath(path);
      const loadedPath = await invoke<string>("load_v4_model", { modelPath: path });
      setLayoutLoaded(true);
      if (loadedPath) setLayoutModelPath(loadedPath);
      return true;
    } catch (e) {
      setErrorMessage(`布局模型下载失败: ${String(e)}`);
      return false;
    } finally {
      setLoading(false);
    }
  }, []);

  const applyScoreThreshold = useCallback(async (nextThreshold: number) => {
    setScoreThreshold(nextThreshold);
    // Caller should invoke runModel with the new threshold if needed
  }, []);

  // ── Load the layout model as soon as the app is usable ───────────
  // Deliberately independent of the hardware probe: that probe shells out to WMI
  // and can take seconds, and the engine already chooses CUDA or CPU by itself,
  // so waiting for it only delayed the load past the first document the user
  // opened. The command answers with the absolute file it actually loaded.
  useEffect(() => {
    if (!environmentReady || startupLoadStarted.current) return;
    startupLoadStarted.current = true;
    void (async () => {
      type DbEntry = { key: string; value: string };
      let stored = "";
      try {
        const rows = await invoke<DbEntry[]>("db_get_all_settings");
        const map: Record<string, string> = {};
        for (const r of rows) map[r.key] = r.value;
        stored = map["ui.layoutModelPath"] || map["ui.v4ModelPath"] || "";
      } catch (e) {
        console.warn("[settings] could not read the stored layout model path:", e);
      }
      const path = stored || DEFAULT_LAYOUT_MODEL_PATH;
      setLayoutModelPath(path);
      setLoading(true);
      try {
        const loadedPath = await invoke<string>("load_v4_model", { modelPath: path });
        setLayoutLoaded(true);
        setErrorMessage("");
        if (loadedPath && loadedPath !== path) setLayoutModelPath(loadedPath);
      } catch (e) {
        setLayoutLoaded(false);
        setErrorMessage(`自动加载布局模型失败（${path}）：${String(e)}`);
      } finally {
        setLoading(false);
      }
    })();
  }, [environmentReady]);

  // ── Load settings from DB on environment ready ───────────────────
  useEffect(() => {
    if (!environmentReady || !acceleratorSettled) return;
    (async () => {
      type DbEntry = { key: string; value: string };
      let rows: DbEntry[] = [];
      try {
        rows = await invoke<DbEntry[]>("db_get_all_settings");
      } catch (e) {
        console.warn("[settings] db_get_all_settings failed, falling back to defaults:", e);
      }
      const map: Record<string, string> = {};
      for (const r of rows) map[r.key] = r.value;

      const readNum = (key: string): number | null => {
        const v = map[key];
        if (v === undefined) return null;
        const n = Number(v);
        return Number.isNaN(n) ? null : n;
      };
      const readBool = (key: string, def: boolean): boolean => {
        const v = map[key];
        return v === undefined ? def : v === "true";
      };
      const readStr = (key: string, def: string): string => {
        const v = map[key];
        return v === undefined || v === null ? def : v;
      };

      const savedThreshold = readNum("ui.scoreThreshold");
      if (savedThreshold !== null) {
        setScoreThreshold(Math.min(1, Math.max(0, savedThreshold)));
      }

      setPdfTextExtractionEnabled(readBool("ui.pdfTextExtractionEnabled", true));

      const savedZoom = readStr("ui.zoomMode", "") as ZoomMode;
      if (savedZoom && ["fit_page", "fit_width", "fit_height", "actual", "custom"].includes(savedZoom)) {
        setZoomMode(savedZoom);
      }

      // Layout model: one path for all three weight formats. The native loader
      // sniffs the file header, so a picked .safetensors or .onnx is as valid as
      // the GGUF, and it reads V3 or V4 weights from any of them.
      if (!nativeCudaReady) {
        console.info("[settings] cuda/nvrtc not detected, layout runs on the native CPU executor");
      }
      // The startup load owns this value: it runs earlier and replaces the
      // stored path with the absolute file it resolved, so do not clobber it
      // with the raw database entry.
      if (!startupLoadStarted.current) {
        const savedLayoutPath =
          readStr("ui.layoutModelPath", "")
          || readStr("ui.v4ModelPath", "")
          || DEFAULT_LAYOUT_MODEL_PATH;
        setLayoutModelPath(savedLayoutPath);
      }

      // OCR settings — same rule as the layout engine: use the native CUDA
      // GLM-OCR runtime when the probe cleared every prerequisite.
      setOcrEnabled(readBool("ocr.enabled", true));
      setOcrModelPath(readStr("ocr.modelPath", "") || "model/GLM-OCR-GGUF");
      // One row per set of weights: the OCR engine is chosen when the model is
      // initialized, so a stored CUDA-variant id from an older build maps back to
      // the plain model id.
      const storedOcrModel = readStr("ocr.modelId", "") || "glm-ocr";
      setOcrModelId(storedOcrModel === "glm-ocr-rust-cuda" ? "glm-ocr" : storedOcrModel);

      // Search index mode
      const savedIndexMode = readStr("search.indexMode", "pdf");
      if (savedIndexMode === "pdf" || savedIndexMode === "ocr") {
        setSearchIndexMode(savedIndexMode);
      }

      // Font size settings
      const savedTextFontSize = readNum("ui.textFontSize");
      if (savedTextFontSize !== null) setTextFontSize(Math.max(10, Math.min(40, savedTextFontSize)));
      const savedAiFontSize = readNum("ui.aiFontSize");
      if (savedAiFontSize !== null) setAiFontSize(Math.max(10, Math.min(40, savedAiFontSize)));

      // Font family settings
      const savedTextFontFamily = readStr("ui.textFontFamily", "");
      if (savedTextFontFamily) setTextFontFamily(savedTextFontFamily);
      const savedAiFontFamily = readStr("ui.aiFontFamily", "");
      if (savedAiFontFamily) setAiFontFamily(savedAiFontFamily);

      // LLM settings
      const savedLlmVendor = readStr("llm.vendor", "deepseek");
      let savedVendorApiKeys: Record<string, string> = {};
      try {
        const raw = map["llm.vendorApiKeys"];
        if (raw) savedVendorApiKeys = JSON.parse(raw);
      } catch { /* ignore parse errors */ }
      const savedLlmBaseUrl = readStr("llm.baseUrl", "")
        || VENDOR_PRESETS[savedLlmVendor]?.baseUrl
        || VENDOR_PRESETS.deepseek.baseUrl;
      let savedLlmModel = readStr("llm.model", "")
        || VENDOR_PRESETS[savedLlmVendor]?.models?.[0]
        || VENDOR_PRESETS.deepseek.models[0];
      // Ark retires old doubao-* model IDs. A stale ID left in the database
      // makes every LLM call fail with InvalidEndpoint.ClosedEndpoint while
      // the UI still looks configured, so migrate platform model IDs that are
      // no longer in the shipped preset. Custom ep-* endpoints are untouched.
      const presetModels = VENDOR_PRESETS[savedLlmVendor]?.models ?? [];
      if (
        savedLlmVendor === "volcengine" &&
        savedLlmModel.startsWith("doubao-") &&
        presetModels.length > 0 &&
        !presetModels.includes(savedLlmModel)
      ) {
        savedLlmModel = presetModels[0];
      }
      setLlmSettings({
        vendor: savedLlmVendor,
        vendorApiKeys: savedVendorApiKeys,
        baseUrl: savedLlmBaseUrl,
        model: savedLlmModel,
      });
    })().finally(() => setSettingsHydrated(true));
  }, [environmentReady, acceleratorSettled]);

  // ── Persist individual settings to DB ────────────────────────────
  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.scoreThreshold", value: String(scoreThreshold) })
      .catch((e) => console.warn("[settings] persist ui.scoreThreshold failed:", e));
  }, [scoreThreshold, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.pdfTextExtractionEnabled", value: String(pdfTextExtractionEnabled) })
      .catch((e) => console.warn("[settings] persist ui.pdfTextExtractionEnabled failed:", e));
  }, [pdfTextExtractionEnabled, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.zoomMode", value: zoomMode })
      .catch((e) => console.warn("[settings] persist ui.zoomMode failed:", e));
  }, [zoomMode, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.layoutModelPath", value: layoutModelPath })
      .catch((e) => console.warn("[settings] persist ui.layoutModelPath failed:", e));
  }, [layoutModelPath, environmentReady]);

  // Older builds read this key to choose a backend; writing it once keeps a
  // database upgraded from them from re-selecting the retired one.
  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.layoutBackend", value: "v4" })
      .catch((e) => console.warn("[settings] persist ui.layoutBackend failed:", e));
  }, [environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.v4ModelPath", value: layoutModelPath })
      .catch((e) => console.warn("[settings] persist ui.v4ModelPath failed:", e));
  }, [layoutModelPath, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ocr.enabled", value: String(ocrEnabled) })
      .catch((e) => console.warn("[settings] persist ocr.enabled failed:", e));
  }, [ocrEnabled, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ocr.modelPath", value: ocrModelPath })
      .catch((e) => console.warn("[settings] persist ocr.modelPath failed:", e));
  }, [ocrModelPath, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ocr.modelId", value: ocrModelId })
      .catch((e) => console.warn("[settings] persist ocr.modelId failed:", e));
  }, [ocrModelId, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "search.indexMode", value: searchIndexMode })
      .catch((e) => console.warn("[settings] persist search.indexMode failed:", e));
  }, [searchIndexMode, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_ai_config", {
      config: {
        vendor: llmSettings.vendor,
        vendor_api_keys: llmSettings.vendorApiKeys,
        base_url: llmSettings.baseUrl,
        model: llmSettings.model,
      },
    }).catch((e) => console.warn("[settings] persist llm config failed:", e));
  }, [llmSettings, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.textFontSize", value: String(textFontSize) })
      .catch((e) => console.warn("[settings] persist ui.textFontSize failed:", e));
  }, [textFontSize, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.aiFontSize", value: String(aiFontSize) })
      .catch((e) => console.warn("[settings] persist ui.aiFontSize failed:", e));
  }, [aiFontSize, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.textFontFamily", value: textFontFamily })
      .catch((e) => console.warn("[settings] persist ui.textFontFamily failed:", e));
  }, [textFontFamily, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.aiFontFamily", value: aiFontFamily })
      .catch((e) => console.warn("[settings] persist ui.aiFontFamily failed:", e));
  }, [aiFontFamily, environmentReady]);

  return {
    // Model
    modelLoaded: layoutLoaded,
    layoutModelPath, setLayoutModelPath,
    layoutLoaded, setLayoutLoaded,
    accelerator,
    scoreThreshold, setScoreThreshold,
    pdfTextExtractionEnabled, setPdfTextExtractionEnabled,
    loading, setLoading,
    errorMessage, setErrorMessage,
    // View
    zoomMode, setZoomMode,
    // OCR
    ocrEnabled, setOcrEnabled,
    ocrModelPath, setOcrModelPath,
    ocrModelId, setOcrModelId,
    // Search index mode
    searchIndexMode, setSearchIndexMode,
    // Font
    textFontSize, setTextFontSize,
    aiFontSize, setAiFontSize,
    textFontFamily, setTextFontFamily,
    aiFontFamily, setAiFontFamily,
    // LLM
    llmSettings, setLlmSettings,
    // Operations
    selectLayoutModel,
    applyScoreThreshold,
    downloadLayoutModel,
  };
}
