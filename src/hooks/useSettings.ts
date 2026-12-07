/**
 * useSettings — Manages all application settings state and persistence to SQLite.
 *
 * Covers: model path, score threshold, zoom mode, OCR config, font settings,
 * LLM settings, and their two-way sync with the Rust settings database.
 */
import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { VENDOR_PRESETS, FONT_PRESETS, type LlmSettings } from "../components/SettingsDialog";
import type { ZoomMode } from "../types";

export type LayoutBackend = "ggml" | "v4";

/** Result of the startup hardware probe (see `commands/env_check.rs`). */
export interface AcceleratorInfo {
  gpu_names: string[];
  nvidia_gpu: boolean;
  cuda: boolean;
  nvrtc: boolean;
  cuda_toolkit: string | null;
  cuda_download_url: string;
}

export function useSettings(environmentReady: boolean) {
  // ── Model ────────────────────────────────────────────────────────
  const [layoutBackend, setLayoutBackend] = useState<LayoutBackend>("v4");
  const [ggmlModelPath, setGgmlModelPath] = useState("model/PP-DocLayoutV3-f32.gguf");
  const [ggmlLoaded, setGgmlLoaded] = useState(false);
  const [ggmlUsingCuda, setGgmlUsingCuda] = useState(true);
  const [v4ModelPath, setV4ModelPath] = useState("model/PP-DocLayoutV4-f32.gguf");
  const [v4Loaded, setV4Loaded] = useState(false);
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
  const selectV4Model = useCallback(async () => {
    setErrorMessage("");
    const selected = await open({
      multiple: false,
      filters: [
        { name: "PP-DocLayout V3/V4", extensions: ["gguf", "safetensors", "onnx"] },
      ],
    });
    if (selected && typeof selected === "string") {
      setV4ModelPath(selected);
      try {
        setLoading(true);
        await invoke("set_ppdl_backend", { backend: "rust" });
        await invoke("load_v4_model", { modelPath: selected });
        setV4Loaded(true);
      } catch (e) {
        setV4Loaded(false);
        setErrorMessage(`布局模型加载失败: ${String(e)}`);
      } finally {
        setLoading(false);
      }
    }
  }, []);

  const applyLayoutBackend = useCallback(async (next: LayoutBackend) => {
    if (next === layoutBackend) return;
    setLayoutBackend(next);
    setErrorMessage("");
    try {
      setLoading(true);
      if (next === "ggml") {
        const msg = await invoke<string>("load_ggml_model", { modelPath: ggmlModelPath });
        setGgmlLoaded(true);
        setGgmlUsingCuda(msg.includes("CUDA"));
      } else {
        const path = v4ModelPath || "model/PP-DocLayoutV4-f32.gguf";
        setV4ModelPath(path);
        await invoke("set_ppdl_backend", { backend: "rust" });
        const msg = await invoke<string>("load_v4_model", { modelPath: path });
        setV4Loaded(true);
        if (!String(msg).includes("Rust")) {
          // The native crate failed to start and the loader parked layout on the
          // GGML engine instead; keep the UI in sync with what actually runs.
          console.warn("[settings] native ppdl backend unavailable:", msg);
        }
      }
    } catch (e) {
      if (next === "ggml") setGgmlLoaded(false);
      else setV4Loaded(false);
      setErrorMessage(`切换布局后端失败: ${String(e)}`);
    } finally {
      setLoading(false);
    }
  }, [layoutBackend, ggmlModelPath, v4ModelPath]);

  const downloadGgmlModel = useCallback(async (): Promise<boolean> => {
    setErrorMessage("");
    try {
      setLoading(true);
      await invoke<string>("download_ggml_model", { targetDir: "model" });
      const path = "model/PP-DocLayoutV3-f32.gguf";
      setGgmlModelPath(path);
      if (layoutBackend === "ggml") {
        const msg = await invoke<string>("load_ggml_model", { modelPath: path });
        setGgmlLoaded(true);
        setGgmlUsingCuda(msg.includes("CUDA"));
      }
      return true;
    } catch (e) {
      setErrorMessage(`GGML 模型下载失败: ${String(e)}`);
      return false;
    } finally {
      setLoading(false);
    }
  }, [layoutBackend]);

  const downloadV4Model = useCallback(async (): Promise<boolean> => {
    setErrorMessage("");
    try {
      setLoading(true);
      await invoke<string>("download_v4_model", { targetDir: "model" });
      const path = "model/PP-DocLayoutV4-f32.gguf";
      setV4ModelPath(path);
      if (layoutBackend === "v4") {
        await invoke("set_ppdl_backend", { backend: "rust" });
        await invoke("load_v4_model", { modelPath: path });
        setV4Loaded(true);
      }
      return true;
    } catch (e) {
      setErrorMessage(`V4 模型下载失败: ${String(e)}`);
      return false;
    } finally {
      setLoading(false);
    }
  }, [layoutBackend]);

  const applyScoreThreshold = useCallback(async (nextThreshold: number) => {
    setScoreThreshold(nextThreshold);
    // Caller should invoke runModel with the new threshold if needed
  }, []);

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

      // Layout backend: V3 runs on GGML, V4 on the native Rust engine, which
      // picks CUDA vs the AVX-512 CPU executor itself. Older builds persisted
      // the ONNX backend and its variants; both fold into the two live values.
      const defaultBackend: LayoutBackend = "v4";
      if (!nativeCudaReady) {
        console.info("[settings] cuda/nvrtc not detected, layout runs on the native CPU executor");
      }
      const backendRaw = readStr("ui.layoutBackend", defaultBackend);
      const savedBackend: LayoutBackend =
        backendRaw === "ggml" || backendRaw === "onnx"
          ? "ggml"
          : backendRaw === "v4" || backendRaw === "v4rust" || backendRaw === "v4onnx"
            ? "v4"
            : defaultBackend;
      setLayoutBackend(savedBackend);
      const savedGgmlPath = readStr("ui.ggmlModelPath", "") || "model/PP-DocLayoutV3-f32.gguf";
      setGgmlModelPath(savedGgmlPath);
      // One path for all three weight formats; the native loader sniffs the file
      // header, so a picked .safetensors or .onnx is as valid as the GGUF.
      const savedV4Path = readStr("ui.v4ModelPath", "") || "model/PP-DocLayoutV4-f32.gguf";
      setV4ModelPath(savedV4Path);
      setLoading(true);
      if (savedBackend === "ggml") {
        invoke<string>("load_ggml_model", { modelPath: savedGgmlPath })
          .then((msg) => {
            setGgmlLoaded(true);
            setGgmlUsingCuda(msg.includes("CUDA"));
          })
          .catch((e) => {
            setGgmlLoaded(false);
            setErrorMessage(`自动加载 GGML 模型失败: ${String(e)}`);
          })
          .finally(() => { setLoading(false); });
      } else {
        invoke("set_ppdl_backend", { backend: "rust" })
          .then(() => invoke("load_v4_model", { modelPath: savedV4Path }))
          .then(() => { setV4Loaded(true); })
          .catch((e) => {
            setV4Loaded(false);
            setErrorMessage(
              `自动加载 V4 模型失败（缺少 ${savedV4Path}？请在设置里下载）：${String(e)}`,
            );
          })
          .finally(() => { setLoading(false); });
      }

      // OCR settings — same rule as the layout engine: use the native CUDA
      // GLM-OCR runtime when the probe cleared every prerequisite.
      setOcrEnabled(readBool("ocr.enabled", true));
      setOcrModelPath(readStr("ocr.modelPath", "") || "model/GLM-OCR-GGUF");
      setOcrModelId(
        readStr("ocr.modelId", "") || (nativeCudaReady ? "glm-ocr-rust-cuda" : "glm-ocr")
      );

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
    void invoke("db_set_setting", { key: "ui.layoutBackend", value: layoutBackend })
      .catch((e) => console.warn("[settings] persist ui.layoutBackend failed:", e));
  }, [layoutBackend, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.ggmlModelPath", value: ggmlModelPath })
      .catch((e) => console.warn("[settings] persist ui.ggmlModelPath failed:", e));
  }, [ggmlModelPath, environmentReady]);

  useEffect(() => {
    if (!persistReady) return;
    void invoke("db_set_setting", { key: "ui.v4ModelPath", value: v4ModelPath })
      .catch((e) => console.warn("[settings] persist ui.v4ModelPath failed:", e));
  }, [v4ModelPath, environmentReady]);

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
    modelLoaded: ggmlLoaded || v4Loaded,
    layoutBackend, applyLayoutBackend,
    ggmlModelPath, setGgmlModelPath,
    ggmlLoaded, setGgmlLoaded,
    ggmlUsingCuda,
    v4ModelPath, setV4ModelPath,
    v4Loaded, setV4Loaded,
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
    selectV4Model,
    applyScoreThreshold,
    downloadGgmlModel,
    downloadV4Model,
  };
}
