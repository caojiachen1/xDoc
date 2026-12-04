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
  const papersListRef = useRef(papersList);
  useEffect(() => { llmSettingsRef.current = llmSettings; });
  useEffect(() => { onPaperRenamedRef.current = onPaperRenamed; });
  useEffect(() => { papersListRef.current = papersList; }, [papersList]);

  // ── Load papers from DB (called on init) ─────────────────────────
  const loadPapersFromDb = useCallback(async () => {
    try {
      const records = await listPapers();
      const papers = records.map(recordToPaperInfo);
      // Backfill fileSize in one batch IPC instead of one call per paper.
      const needsBackfill = papers.filter(p => !p.fileSize);
      if (needsBackfill.length > 0) {
        const targets = needsBackfill.map(p => p.managedPath || p.path);
        try {
          const sizes = await invoke<(number | null)[]>("paper_file_sizes", { paths: targets });
          needsBackfill.forEach((p, i) => {
            if (sizes[i]) p.fileSize = sizes[i] as number;
          });
          const updated = needsBackfill.filter(p => p.fileSize);
          await Promise.all(updated.map(p =>
            savePaper(paperInfoToRecord(p)).catch(() => { /* non-fatal */ })
          ));
        } catch (e) {
          console.warn("[App] batch file-size backfill failed:", e);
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
    if (newPapers.length > 0) {
      setPapersList(prev => {
        const existing = new Set(prev.map(p => p.originalPath || p.path));
        return [...prev, ...newPapers.filter(p => !existing.has(p.originalPath || p.path))];
      });
    }
  }, [papersList]);

  // ── Delete paper ─────────────────────────────────────────────────
  const handleDeletePaper = useCallback(async (id: string) => {
    const paper = papersListRef.current.find(p => p.id === id);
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
    let currentPath = paper.path;
    let currentName = paper.name;
    let fastTitle: string | null = null;
    // Start the (slow) base64 read in parallel with the fast title pass; the
    // bytes stay valid across the rename because it is the same file.
    const base64Promise = invoke<string>("read_file_base64", { filePath: currentPath })
      .catch((e) => { console.warn("[App] read_file_base64 failed:", e); return ""; });

    // Phase 1: rename immediately from the fast Rust CRF title, so the file is
    // renamed in ~100ms instead of waiting for layout/OCR/CrossRef.
    try {
      fastTitle = await invoke<string | null>("paper_extract_title_fast", { filePath: currentPath });
      if (fastTitle && fastTitle.trim()) {
        const newPath = await renamePaper(currentPath, fastTitle.trim());
        if (newPath !== currentPath) {
          onPaperRenamedRef.current?.(paperId, currentPath, newPath);
          currentPath = newPath;
          currentName = newPath.replace(/\\/g, "/").split("/").pop() || currentName;
          const early: PaperInfo = {
            ...(papersListRef.current.find(p => p.id === paperId) || paper),
            path: currentPath, managedPath: currentPath, name: currentName,
          };
          setPapersList(prev => prev.map(p => p.id === paperId ? early : p));
          try { await savePaper(paperInfoToRecord(early)); } catch (e) { console.warn("[App] save early rename failed:", e); }
        }
      }
    } catch (e) {
      console.warn("[App] fast title extraction failed:", e);
    }

    try {
      let base64Data = await base64Promise;
      if (!base64Data) {
        // The file was renamed while the read was in flight; retry with the
        // current path before giving up.
        base64Data = await invoke<string>("read_file_base64", { filePath: currentPath });
      }
      if (!base64Data) throw new Error("failed to read PDF bytes");
      const metadata = await extractMetadataEnhanced(currentPath, base64Data, llmSettingsRef.current);
      const latest = papersListRef.current.find(p => p.id === paperId) || paper;
      let renamedPaper: PaperInfo = {
        ...latest, path: currentPath, managedPath: currentPath, name: currentName,
        metadata, metadataExtracted: true,
      };
      // Phase 2: only rename again when the full pipeline improved the title.
      const normalize = (s: string) => s.replace(/\s+/g, " ").trim().toLowerCase();
      const sameAsFast = !!fastTitle && normalize(metadata.title || "") === normalize(fastTitle);
      if (metadata.title && renamedPaper.managedPath && !sameAsFast) {
        try {
          const oldPath = currentPath;
          const newPath = await renamePaper(currentPath, metadata.title);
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
      // Do not mark extraction as completed: the paper should be retryable
      // instead of staying permanently blank.
      const latest = papersListRef.current.find(p => p.id === paperId) || paper;
      const updatedPaper: PaperInfo = { ...latest, path: currentPath, managedPath: currentPath, name: currentName };
      setPapersList(prev => prev.map(p => p.id === paperId ? updatedPaper : p));
      try { await savePaper(paperInfoToRecord(updatedPaper)); } catch (e2) { console.warn("[App] save metadata flag failed:", e2); }
    } finally {
      setExtractingPaperId(null);
    }
  }, [papersList]);

  // ── Translation updates ──────────────────────────────────────────
  const handleUpdateTitleTranslation = useCallback(async (paperId: string, translation: string) => {
    const paper = papersListRef.current.find(p => p.id === paperId);
    if (!paper) return;
    const updated: PaperInfo = { ...paper, metadata: { ...paper.metadata, titleTranslation: translation } };
    setPapersList(prev => prev.map(p => p.id === paperId ? { ...p, metadata: { ...p.metadata, titleTranslation: translation } } : p));
    try { await savePaper(paperInfoToRecord(updated)); } catch (e) { console.warn("[App] persist titleTranslation failed:", e); }
  }, []);

  const handleUpdateAbstractTranslation = useCallback(async (paperId: string, translation: string) => {
    const paper = papersListRef.current.find(p => p.id === paperId);
    if (!paper) return;
    const updated: PaperInfo = { ...paper, metadata: { ...paper.metadata, abstractTranslation: translation } };
    setPapersList(prev => prev.map(p => p.id === paperId ? { ...p, metadata: { ...p.metadata, abstractTranslation: translation } } : p));
    try { await savePaper(paperInfoToRecord(updated)); } catch (e) { console.warn("[App] persist abstractTranslation failed:", e); }
  }, []);

  // ── Favorites ────────────────────────────────────────────────────
  const handleToggleFavorite = useCallback(async (paperId: string) => {
    const paper = papersListRef.current.find(p => p.id === paperId);
    if (!paper) return;
    const nextFavorite = !paper.favorite;
    papersListRef.current = papersListRef.current.map(p => p.id === paperId ? { ...p, favorite: nextFavorite } : p);
    setPapersList(papersListRef.current);
    try { await savePaper(paperInfoToRecord({ ...paper, favorite: nextFavorite })); }
    catch (e) { console.warn("[App] persist favorite failed:", e); }
  }, []);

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
    handleToggleFavorite,
  };
}
