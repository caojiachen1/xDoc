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

export type LayoutBackend = "ggml" | "onnx" | "v4";

export function useSettings(environmentReady: boolean) {
  // ── Model ────────────────────────────────────────────────────────
  const [modelPath, setModelPath] = useState("");
  const [modelLoaded, setModelLoaded] = useState(false);
  const [layoutBackend, setLayoutBackend] = useState<LayoutBackend>("ggml");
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

  // ── View ─────────────────────────────────────────────────────────
  const [zoomMode, setZoomMode] = useState<ZoomMode>("fit_page");

  // ── OCR settings ─────────────────────────────────────────────────
  const [ocrEnabled, setOcrEnabled] = useState(true);
  const [ocrModelPath, setOcrModelPath] = useState("");
  const [ocrModelId, setOcrModelId] = useState("glm-ocr");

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
  const selectModel = useCallback(async () => {
    setErrorMessage("");
    const selected = await open({
      multiple: false,
      filters: [{ name: "ONNX Model", extensions: ["onnx"] }],
    });
    if (selected && typeof selected === "string") {
      setModelPath(selected);
      try {
        setLoading(true);
        await invoke("load_model", { modelPath: selected });
        setModelLoaded(true);
      } catch (e) {
        setModelLoaded(false);
        setErrorMessage(`模型加载失败: ${String(e)}`);
      } finally {
        setLoading(false);
      }
    }
  }, []);

  const selectV4Model = useCallback(async () => {
    setErrorMessage("");
    const selected = await open({
      multiple: false,
      filters: [
        { name: "PP-DocLayoutV4", extensions: ["gguf", "onnx"] },
      ],
    });
    if (selected && typeof selected === "string") {
      setV4ModelPath(selected);
      try {
        setLoading(true);
        await invoke("load_v4_model", { modelPath: selected });
        setV4Loaded(true);
      } catch (e) {
        setV4Loaded(false);
        setErrorMessage(`V4 模型加载失败: ${String(e)}`);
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
      } else if (next === "v4") {
        const path = v4ModelPath || "model/PP-DocLayoutV4-f32.gguf";
        setV4ModelPath(path);
        await invoke("load_v4_model", { modelPath: path });
        setV4Loaded(true);
      } else {
        const path = modelPath || "model/PP-DocLayoutV3.onnx";
        setModelPath(path);
        await invoke("load_model", { modelPath: path });
        setModelLoaded(true);
      }
    } catch (e) {
      if (next === "ggml") setGgmlLoaded(false);
      else if (next === "v4") setV4Loaded(false);
      else setModelLoaded(false);
      setErrorMessage(`切换布局后端失败: ${String(e)}`);
    } finally {
      setLoading(false);
    }
  }, [layoutBackend, ggmlModelPath, modelPath, v4ModelPath]);

  const downloadOnnxModel = useCallback(async (): Promise<boolean> => {
    setErrorMessage("");
    try {
      setLoading(true);
      await invoke<string>("download_onnx_model", { targetDir: "model" });
      const path = "model/PP-DocLayoutV3.onnx";
      setModelPath(path);
      if (layoutBackend === "onnx") {
        await invoke("load_model", { modelPath: path });
        setModelLoaded(true);
      }
      return true;
    } catch (e) {
      setErrorMessage(`ONNX 模型下载失败: ${String(e)}`);
      return false;
    } finally {
      setLoading(false);
    }
  }, [layoutBackend]);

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
    if (!environmentReady) return;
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

      const savedModelPath = readStr("ui.modelPath", "") || "model/PP-DocLayoutV3.onnx";
      setModelPath(savedModelPath);

      // Layout backend: ggml (default), onnx (V3) or v4; load the matching model.
      const backendRaw = readStr("ui.layoutBackend", "ggml");
      const savedBackend: LayoutBackend =
        backendRaw === "onnx" || backendRaw === "v4" ? backendRaw : "ggml";
      setLayoutBackend(savedBackend);
      const savedGgmlPath = readStr("ui.ggmlModelPath", "") || "model/PP-DocLayoutV3-f32.gguf";
      setGgmlModelPath(savedGgmlPath);
      const savedV4Path = readStr("ui.v4ModelPath", "") || "model/PP-DocLayoutV4-f32.gguf";
      // Migrate the old ONNX default to the ggml default; custom .onnx paths
      // are preserved so ORT can still be selected deliberately.
      const v4Path = savedV4Path.endsWith("PP-DocLayoutV4.onnx")
        ? "model/PP-DocLayoutV4-f32.gguf"
        : savedV4Path;
      setV4ModelPath(v4Path);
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
      } else if (savedBackend === "v4") {
        invoke("load_v4_model", { modelPath: v4Path })
          .then(() => { setV4Loaded(true); })
          .catch((e) => {
            setV4Loaded(false);
            setErrorMessage(`自动加载 V4 模型失败: ${String(e)}`);
          })
          .finally(() => { setLoading(false); });
      } else {
        invoke("load_model", { modelPath: savedModelPath })
          .then(() => { setModelLoaded(true); })
          .catch((e) => {
            setModelLoaded(false);
            setErrorMessage(`自动加载模型失败: ${String(e)}`);
          })
          .finally(() => { setLoading(false); });
      }

      // OCR settings
      setOcrEnabled(readBool("ocr.enabled", true));
      setOcrModelPath(readStr("ocr.modelPath", "") || "model/GLM-OCR-GGUF");
      setOcrModelId(readStr("ocr.modelId", "") || "glm-ocr");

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
  }, [environmentReady]);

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
    const op = modelPath
      ? invoke("db_set_setting", { key: "ui.modelPath", value: modelPath })
      : invoke("db_delete_setting", { key: "ui.modelPath" });
    void op.catch((e) => console.warn("[settings] persist ui.modelPath failed:", e));
  }, [modelPath, environmentReady]);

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
    modelPath, setModelPath,
    modelLoaded, setModelLoaded,
    layoutBackend, applyLayoutBackend,
    ggmlModelPath, setGgmlModelPath,
    ggmlLoaded, setGgmlLoaded,
    ggmlUsingCuda,
    v4ModelPath, setV4ModelPath,
    v4Loaded, setV4Loaded,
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
    selectModel,
    selectV4Model,
    applyScoreThreshold,
    downloadGgmlModel,
    downloadV4Model,
    downloadOnnxModel,
  };
}
