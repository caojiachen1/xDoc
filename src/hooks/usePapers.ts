/**
 * usePapers — Paper library management (import, delete, metadata extraction).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type { PaperInfo } from "../components/HomePage";
import { extractMetadataEnhanced } from "../utils/pdfMetadata";
import {
  copyToManaged,
  savePaper,
  listPapers,
  deletePaper as dbDeletePaper,
  renamePaper,
  recordToPaperInfo,
  paperInfoToRecord,
} from "../utils/paperDb";

export function usePapers(
  onPaperDeleted: (paper: PaperInfo) => void,
  onPaperRenamed?: (paperId: string, oldPath: string, newPath: string) => void,
  llmSettings?: { vendor: string; baseUrl: string; vendorApiKeys: Record<string, string>; model?: string },
) {
  const [papersList, setPapersList] = useState<PaperInfo[]>([]);
  const [extractingPaperId, setExtractingPaperId] = useState<string | null>(null);

  // Latest-value refs: memoized handlers below would otherwise capture these
  // once and keep using a stale LLM config / rename callback.
  const llmSettingsRef = useRef(llmSettings);
  const onPaperRenamedRef = useRef(onPaperRenamed);
  useEffect(() => { llmSettingsRef.current = llmSettings; });
  useEffect(() => { onPaperRenamedRef.current = onPaperRenamed; });

  // ── Load papers from DB (called on init) ─────────────────────────
  const loadPapersFromDb = useCallback(async () => {
    try {
      const records = await listPapers();
      const papers = records.map(recordToPaperInfo);
      // Backfill fileSize
      const needsBackfill = papers.filter(p => !p.fileSize);
      if (needsBackfill.length > 0) {
        for (const p of needsBackfill) {
          const target = p.managedPath || p.path;
          try {
            const size = await invoke<number>("paper_file_size", { filePath: target });
            p.fileSize = size;
          } catch { /* non-fatal */ }
        }
        for (const p of needsBackfill) {
          if (p.fileSize) {
            try { await savePaper(paperInfoToRecord(p)); } catch { /* non-fatal */ }
          }
        }
      }
      setPapersList(papers);
      console.log(`[App] loaded ${papers.length} papers from database`);
    } catch (e) {
      console.warn("[App] failed to load papers from DB:", e);
    }
  }, []);

  // ── Import papers via file dialog ────────────────────────────────
  const handleImportPapers = useCallback(async () => {
    const selected = await open({
      multiple: true,
      filters: [{ name: "Documents", extensions: ["pdf", "png", "jpg", "jpeg", "bmp", "webp"] }],
    });
    if (selected && Array.isArray(selected)) {
      const existingPaths = new Set(papersList.map(p => p.originalPath));
      const newPapers: PaperInfo[] = [];
      for (const sourcePath of selected) {
        if (existingPaths.has(sourcePath)) continue;
        const id = `paper-${Date.now()}-${Math.random().toString(36).substr(2, 9)}`;
        const name = sourcePath.replace(/\\/g, "/").split("/").pop() || sourcePath;
        try {
          const managedPath = await copyToManaged(sourcePath, id);
          let fileSize: number | undefined;
          try { fileSize = await invoke<number>("paper_file_size", { filePath: managedPath }); } catch {}
          const paper: PaperInfo = {
            id, name, path: managedPath, originalPath: sourcePath,
            managedPath, importDate: new Date().toISOString(), fileSize,
          };
          await savePaper(paperInfoToRecord(paper));
          newPapers.push(paper);
        } catch (e) {
          console.error(`[App] failed to import ${name}:`, e);
        }
      }
      if (newPapers.length > 0) setPapersList(prev => [...prev, ...newPapers]);
    }
  }, [papersList]);

  // ── Import from drag-and-drop paths ──────────────────────────────
  const handleDropImport = useCallback(async (paths: string[]) => {
    const existingPaths = new Set(papersList.map(p => p.originalPath));
    const newPapers: PaperInfo[] = [];
    for (const sourcePath of paths) {
      if (existingPaths.has(sourcePath)) continue;
      const id = `paper-${Date.now()}-${Math.random().toString(36).substr(2, 9)}`;
      const name = sourcePath.replace(/\\/g, "/").split("/").pop() || sourcePath;
      try {
        const managedPath = await copyToManaged(sourcePath, id);
        let fileSize: number | undefined;
        try { fileSize = await invoke<number>("paper_file_size", { filePath: managedPath }); } catch {}
        const paper: PaperInfo = {
          id, name, path: managedPath, originalPath: sourcePath,
          managedPath, importDate: new Date().toISOString(), fileSize,
        };
        await savePaper(paperInfoToRecord(paper));
        newPapers.push(paper);
      } catch (e) {
        console.error(`[App] failed to import dropped file ${name}:`, e);
      }
    }
    if (newPapers.length > 0) setPapersList(prev => [...prev, ...newPapers]);
  }, [papersList]);

  // ── Delete paper ─────────────────────────────────────────────────
  const handleDeletePaper = useCallback(async (id: string) => {
    const paper = papersList.find(p => p.id === id);
    if (!paper) return;
    try {
      await dbDeletePaper(id);              // 先删数据库，失败则不更新 UI
      setPapersList(prev => prev.filter(p => p.id !== id));  // DB 成功后才更新 UI
      onPaperDeleted(paper);
    } catch (e) {
      console.error("[App] failed to delete paper from DB:", e);
    }
  }, [papersList, onPaperDeleted]);

  // ── Extract metadata for a paper ─────────────────────────────────
  const handleExtractMetadata = useCallback(async (paperId: string, force = false) => {
    const paper = papersList.find(p => p.id === paperId);
    if (!paper) return;
    // Skip if already extracted (unless forced)
    if (paper.metadataExtracted && !force) return;
    setExtractingPaperId(paperId);
    try {
      const base64Data = await invoke<string>("read_file_base64", { filePath: paper.path });
      const metadata = await extractMetadataEnhanced(paper.path, base64Data, llmSettingsRef.current);
      let renamedPaper = { ...paper, metadata, metadataExtracted: true };
        if (metadata.title && paper.managedPath) {
          try {
            const oldPath = paper.path;
            // Rename: use OCR title for Chinese papers too (XMP is often garbled)
            const newPath = await renamePaper(paper.managedPath, metadata.title);
            renamedPaper.path = newPath;
            renamedPaper.managedPath = newPath;
            renamedPaper.name = newPath.replace(/\\/g, "/").split("/").pop() || renamedPaper.name;
            if (oldPath !== newPath) onPaperRenamedRef.current?.(paperId, oldPath, newPath);
          } catch (e) { console.warn("[App] rename failed:", e); }
        }
      setPapersList(prev => prev.map(p => p.id === paperId ? renamedPaper : p));
      try { await savePaper(paperInfoToRecord(renamedPaper)); } catch (e) { console.warn("[App] save metadata failed:", e); }
    } catch (e) {
      console.error("Metadata extraction failed:", e);
      const updatedPaper: PaperInfo = { ...paper, metadataExtracted: true };
      setPapersList(prev => prev.map(p => p.id === paperId ? updatedPaper : p));
      try { await savePaper(paperInfoToRecord(updatedPaper)); } catch (e2) { console.warn("[App] save metadata flag failed:", e2); }
    } finally {
      setExtractingPaperId(null);
    }
  }, [papersList]);

  // ── Translation updates ──────────────────────────────────────────
  const handleUpdateTitleTranslation = useCallback(async (paperId: string, translation: string) => {
    const paper = papersList.find(p => p.id === paperId);
    if (!paper) return;
    const updated: PaperInfo = { ...paper, metadata: { ...paper.metadata, titleTranslation: translation } };
    setPapersList(prev => prev.map(p => p.id === paperId ? updated : p));
    try { await savePaper(paperInfoToRecord(updated)); } catch (e) { console.warn("[App] persist titleTranslation failed:", e); }
  }, [papersList]);

  const handleUpdateAbstractTranslation = useCallback(async (paperId: string, translation: string) => {
    const paper = papersList.find(p => p.id === paperId);
    if (!paper) return;
    const updated: PaperInfo = { ...paper, metadata: { ...paper.metadata, abstractTranslation: translation } };
    setPapersList(prev => prev.map(p => p.id === paperId ? updated : p));
    try { await savePaper(paperInfoToRecord(updated)); } catch (e) { console.warn("[App] persist abstractTranslation failed:", e); }
  }, [papersList]);

  return {
    papersList, setPapersList,
    extractingPaperId,
    loadPapersFromDb,
    handleImportPapers,
    handleDropImport,
    handleDeletePaper,
    handleExtractMetadata,
    handleUpdateTitleTranslation,
    handleUpdateAbstractTranslation,
  };
}
