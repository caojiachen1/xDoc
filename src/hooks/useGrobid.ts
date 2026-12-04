/**
 * useGrobid — Grobid academic paper parsing (async, batch, and structure-only).
 *
 * Manages: single-document parse, batch queue processing, cross-validation
 * with extracted metadata, and cache management.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { GrobidDocumentOutput } from "../types";
import type { PaperInfo } from "../components/HomePage";
import type { PaperMetadata } from "../utils/pdfMetadata";
import { savePaper, paperInfoToRecord } from "../utils/paperDb";

export type GrobidStatus = "pending" | "parsing" | "done" | "error";

export function useGrobid(
  documentPath: string,
  papersList: PaperInfo[],
) {
  // ── Single-document parse state ──────────────────────────────────
  const [grobidLoading, setGrobidLoading] = useState(false);
  const [grobidDocument, setGrobidDocument] = useState<GrobidDocumentOutput | null>(null);
  const [grobidError, setGrobidError] = useState("");
  const grobidParsedPathRef = useRef("");
  const grobidCancelledRef = useRef(false);

  // ── Batch parse state ────────────────────────────────────────────
  const [grobidStatusMap, setGrobidStatusMap] = useState<Record<string, GrobidStatus>>({});
  const [hydrationTick, setHydrationTick] = useState(0);
  const grobidBatchRunningRef = useRef(false);
  const grobidBatchQueueRef = useRef<string[]>([]);
  const renamedPathsRef = useRef<Record<string, string>>({});

  const resolveRenamedPath = (path: string): string => {
    let resolved = path;
    for (let i = 0; i < 8; i++) {
      const next = renamedPathsRef.current[resolved];
      if (!next || next === resolved) break;
      resolved = next;
    }
    return resolved;
  };

  // ── Hydrate status icons from cached parses ──────────────────────
  // Without this, every restart shows “—” for papers that already have a
  // valid sidecar cache and then re-parses the whole library.
  const statusHydratedRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    const pendingPaths = papersList
      .filter(p => p.path.toLowerCase().endsWith(".pdf"))
      .map(p => p.path)
      .filter(p => !statusHydratedRef.current.has(p));
    if (pendingPaths.length === 0) return;
    pendingPaths.forEach(p => statusHydratedRef.current.add(p));
    let cancelled = false;
    invoke<boolean[]>("grobid_cache_status", { paths: pendingPaths })
      .then((flags) => {
        if (cancelled) return;
        setGrobidStatusMap(prev => {
          const next = { ...prev };
          pendingPaths.forEach((p, i) => {
            if (flags[i] && !next[p]) next[p] = "done";
          });
          return next;
        });
        // Let the batch scheduler know it can now decide what really needs
        // parsing without starting the JVM for already-cached papers.
        setHydrationTick(t => t + 1);
      })
      .catch((e) => {
        // Allow a later papers update to retry instead of permanently
        // treating these paths as hydrated.
        pendingPaths.forEach(p => statusHydratedRef.current.delete(p));
        setHydrationTick(t => t + 1);
        console.warn("[Grobid] cache status check failed:", e);
      });
    return () => { cancelled = true; };
  }, [papersList]);

  // ── Trigger Grobid parse for a single PDF ────────────────────────
  const triggerGrobidParse = useCallback((path: string, force: boolean = false) => {
    if (!path || !path.toLowerCase().endsWith(".pdf")) return;
    if (!force && grobidParsedPathRef.current === path) return;
    grobidParsedPathRef.current = path;
    grobidCancelledRef.current = false;
    setGrobidLoading(true);
    setGrobidError("");
    setGrobidDocument(null);
    setGrobidStatusMap(prev => ({ ...prev, [path]: "parsing" }));

    invoke<GrobidDocumentOutput>(
      "grobid_parse_document",
      force ? { filePath: path, force: true } : { filePath: path },
    )
      .then((doc) => {
        setGrobidStatusMap(prev => ({ ...prev, [path]: "done" }));
        // A different document may have been opened while this parse ran.
        if (grobidCancelledRef.current || grobidParsedPathRef.current !== path) return;
        setGrobidDocument(doc);
        setGrobidLoading(false);
      })
      .catch((e) => {
        setGrobidStatusMap(prev => ({ ...prev, [path]: "error" }));
        if (grobidCancelledRef.current || grobidParsedPathRef.current !== path) return;
        setGrobidError(String(e));
        setGrobidLoading(false);
      });
  }, []);

  // ── Re-parse structure only (keeps cached metadata/refs) ─────────
  const triggerGrobidStructureOnly = useCallback(() => {
    const path = documentPath;
    if (!path) return;
    grobidParsedPathRef.current = path;
    setGrobidLoading(true);
    setGrobidError("");
    setGrobidStatusMap(prev => ({ ...prev, [path]: "parsing" }));
    invoke<GrobidDocumentOutput>("grobid_parse_document", { filePath: path, structureOnly: true })
      .then((doc) => {
        setGrobidStatusMap(prev => ({ ...prev, [path]: "done" }));
        if (grobidParsedPathRef.current !== path) return;
        setGrobidDocument(doc);
        setGrobidLoading(false);
      })
      .catch((e) => {
        setGrobidStatusMap(prev => ({ ...prev, [path]: "error" }));
        if (grobidParsedPathRef.current !== path) return;
        setGrobidError(String(e));
        setGrobidLoading(false);
      });
  }, [documentPath]);

  // ── Clear Grobid cache and force re-parse ────────────────────────
  const handleClearGrobidCacheAndReparse = useCallback(async () => {
    const path = documentPath;
    if (!path) return;
    try {
      await invoke("grobid_clear_cache", { filePath: path });
    } catch (e) {
      console.warn("[Grobid] clear cache failed:", e);
    }
    setGrobidDocument(null);
    triggerGrobidParse(path, true);
  }, [documentPath, triggerGrobidParse]);

  // ── Clear metadata cache and re-extract ──────────────────────────
  const handleClearMetadataAndReparse = useCallback(async (
    resetPaper: () => PaperInfo | undefined,
    extractMetadata: (paper: PaperInfo) => Promise<void>,
  ) => {
    const paper = resetPaper();
    if (!paper) return;
    try {
      await extractMetadata(paper);
    } catch (e) {
      console.error("[App] reset metadata failed:", e);
    }
  }, []);

  // ── Batch queue processing ──────────────────────────────────────
  const processGrobidBatch = useCallback(async (
    crossValidate: (path: string, doc: GrobidDocumentOutput) => void,
  ) => {
    if (grobidBatchRunningRef.current) return;
    grobidBatchRunningRef.current = true;
    try {
      while (grobidBatchQueueRef.current.length > 0) {
        const path = grobidBatchQueueRef.current.shift()!;
        const resolvedPath = resolveRenamedPath(path);
        setGrobidStatusMap(prev => ({ ...prev, [resolvedPath]: "parsing" }));
        try {
          const result = await invoke<GrobidDocumentOutput>("grobid_parse_document", { filePath: path });
          crossValidate(path, result);
          setGrobidStatusMap(prev => ({ ...prev, [resolveRenamedPath(path)]: "done" }));
        } catch (e) {
          console.error(`[Grobid batch] parse failed for ${path}:`, e);
          setGrobidStatusMap(prev => ({ ...prev, [resolveRenamedPath(path)]: "error" }));
        }
      }
    } finally {
      grobidBatchRunningRef.current = false;
    }
  }, []);

  // ── Cross-validate Grobid metadata with extracted metadata ───────
  const crossValidateGrobidMeta = useCallback((path: string, doc: GrobidDocumentOutput, currentPapers: PaperInfo[]): PaperInfo[] => {
    // Follow rename chains recorded by remapPath (in-flight parses report the
    // path they started with).
    let resolvedPath = path;
    for (let i = 0; i < 8; i++) {
      const next = renamedPathsRef.current[resolvedPath];
      if (!next || next === resolvedPath) break;
      resolvedPath = next;
    }
    // Find paper by path OR managedPath (handles renamed papers)
    const paper = currentPapers.find(p => p.path === resolvedPath || p.managedPath === resolvedPath);
    if (!paper) return currentPapers;

    const existing = paper.metadata;
    const grobid = doc.metadata;

    // CJK detection: check ALL possible sources
    const hasCJK = (s: string | undefined | null) => !!s && /[\u4e00-\u9fff\u3040-\u309f\u30a0-\u30ff\uac00-\ud7af]/.test(s);

    // Check if this is a CJK paper from ANY source:
    // 1. Grobid's own title/abstract/authors (most reliable indicator)
    // 2. Existing metadata
    // 3. PDF filename
    const grobidHasCJK = hasCJK(grobid.title) || hasCJK(grobid.abstract_text)
      || (grobid.authors?.some(a => hasCJK(a.full_name)) ?? false);
    const existingHasCJK = hasCJK(existing?.title) || hasCJK(existing?.abstract)
      || (existing?.authors?.some(a => hasCJK(a)) ?? false)
      || (existing?.keywords?.some(k => hasCJK(k)) ?? false);
    const filenameHasCJK = hasCJK(paper.name);

    if (grobidHasCJK || existingHasCJK || filenameHasCJK) {
      // Chinese/CJK paper: skip ALL Grobid metadata, OCR is the authoritative source
      console.log("[Grobid] CJK paper detected — skipping metadata cross-validation:", paper.name);
      return currentPapers;
    }

    // English papers: merge Grobid metadata
    const merged: PaperMetadata = { ...(existing ?? {}) };

    // Title: prefer Grobid if existing is empty or filename-like
    if (grobid.title) {
      const grobidClean = grobid.title.replace(/\s+/g, " ").trim();
      const existingClean = (merged.title || "").replace(/\s+/g, " ").trim();
      if (!existingClean || existingClean.length < 5 || existingClean === paper.name.replace(/\.pdf$/i, "")) {
        merged.title = grobidClean;
      }
    }

    // Abstract: only fill in if missing
    if (!merged.abstract && grobid.abstract_text) {
      merged.abstract = grobid.abstract_text;
    }

    // Authors: only fill in if missing
    if ((!merged.authors || merged.authors.length === 0) && grobid.authors.length > 0) {
      merged.authors = grobid.authors
        .map(a => a.full_name || [a.first_name, a.middle_name, a.last_name].filter(Boolean).join(" "))
        .filter(Boolean);
    }

    // DOI
    if (!merged.doi && grobid.doi) merged.doi = grobid.doi;

    // Date
    if (!merged.date && grobid.date?.year) {
      merged.date = [grobid.date.year, grobid.date.month, grobid.date.day].filter(Boolean).join("-");
    }

    // Venue
    if (!merged.journal && grobid.venue?.name) merged.journal = grobid.venue.name;
    if (!merged.volume && grobid.venue?.volume) merged.volume = grobid.venue.volume;
    if (!merged.issue && grobid.venue?.issue) merged.issue = grobid.venue.issue;
    if (!merged.pages && grobid.venue?.pages) merged.pages = grobid.venue.pages;
    if (!merged.publisher && grobid.venue?.publisher) merged.publisher = grobid.venue.publisher;

    // Keywords: only merge additional ones
    if ((!merged.keywords || merged.keywords.length === 0) && grobid.keywords.length > 0) {
      merged.keywords = grobid.keywords;
    } else if (merged.keywords && grobid.keywords.length > 0) {
      const existingLower = new Set(merged.keywords.map(k => k.toLowerCase()));
      for (const kw of grobid.keywords) {
        if (!existingLower.has(kw.toLowerCase())) {
          merged.keywords.push(kw);
        }
      }
    }

    const updatedPaper: PaperInfo = { ...paper, metadata: merged, metadataExtracted: true };
    savePaper(paperInfoToRecord(updatedPaper)).catch(e => console.warn("[Grobid] save cross-validated metadata failed:", e));
    return currentPapers.map(p => p.id === paper.id ? updatedPaper : p);
  }, []);

  // ── CJK detection helper ─────────────────────────────────────────
  const isCJKPaper = (paper: PaperInfo): boolean => {
    const hasCJK = (s: string | undefined | null) => !!s && /[\u4e00-\u9fff\u3040-\u309f\u30a0-\u30ff\uac00-\ud7af]/.test(s);
    return hasCJK(paper.name)
      || hasCJK(paper.metadata?.title)
      || hasCJK(paper.metadata?.abstract)
      || (paper.metadata?.authors?.some(a => hasCJK(a)) ?? false);
  };

  // ── Start batch parsing ──────────────────────────────────────────
  const startGrobidBatch = useCallback(async (papers: PaperInfo[], crossValidate: (path: string, doc: GrobidDocumentOutput) => void) => {
    const pdfPaths = papers
      .filter(p => p.path.toLowerCase().endsWith(".pdf"))
      .filter(p => !isCJKPaper(p))  // Skip CJK papers — OCR is authoritative
      .map(p => p.path);
    // Wait for the cheap cache-status pass before deciding what to parse,
    // otherwise startup batch-parses the whole library and launches the JVM
    // even though every paper already has a fresh sidecar.
    if (pdfPaths.some(p => !statusHydratedRef.current.has(p))) return;
    const newPaths = pdfPaths.filter(p =>
      !grobidBatchQueueRef.current.includes(p) &&
      grobidStatusMap[p] !== "done" &&
      grobidStatusMap[p] !== "parsing"
    );
    if (newPaths.length === 0) return;

    grobidBatchQueueRef.current.push(...newPaths);
    setGrobidStatusMap(prev => {
      const updated = { ...prev };
      for (const p of newPaths) updated[p] = "pending";
      return updated;
    });
    try {
      // Only pay the JVM startup cost when there is actually something to
      // parse; a fully cached library never launches the engine.
      await invoke("grobid_ensure_ready");
      processGrobidBatch(crossValidate);
    } catch (e) {
      console.error("[Grobid] engine init failed:", e);
      setGrobidStatusMap(prev => {
        const updated = { ...prev };
        for (const p of newPaths) updated[p] = "error";
        return updated;
      });
    }
  }, [grobidStatusMap, processGrobidBatch]);

  // ── Grobid event listener for async parse progress ───────────────
  // Batch parsing emits events for many files; only apply events that
  // belong to the currently open document so batch runs can't clobber
  // the single-document state.
  const documentPathRef = useRef(documentPath);
  useEffect(() => { documentPathRef.current = documentPath; }, [documentPath]);

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    listen<{
      status: string;
      message: string;
      file_path: string | null;
      result: GrobidDocumentOutput | null;
      error: string | null;
    }>("grobid-parse-event", (event) => {
      if (cancelled) return;
      const { file_path: eventPath, status, result, error } = event.payload;
      // Follow rename chains so a parse that started before a rename still
      // updates the status icon of the paper's new path.
      let resolvedPath = eventPath;
      if (eventPath) {
        resolvedPath = resolveRenamedPath(eventPath);
        const nextStatus: GrobidStatus | null =
          status === "parsing" ? "parsing"
          : status === "initializing" ? "pending"
          : status === "completed" ? "done"
          : status === "error" ? "error"
          : null;
        if (nextStatus) {
          setGrobidStatusMap(prev => ({ ...prev, [resolvedPath!]: nextStatus }));
        }
      }
      const isCurrentDocument =
        !eventPath || eventPath === documentPathRef.current || resolvedPath === documentPathRef.current;
      if (!isCurrentDocument) return;
      if (status === "initializing" || status === "parsing") {
        setGrobidLoading(true);
        setGrobidError("");
      } else if (status === "completed") {
        setGrobidLoading(false);
        if (result) setGrobidDocument(result);
      } else if (status === "error") {
        setGrobidLoading(false);
        setGrobidError(error || "未知错误");
      }
    }).then((fn) => {
      if (cancelled) { fn(); return; }
      unlisten = fn;
    });
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  // ── Reset state ──────────────────────────────────────────────────
  const clearGrobidState = useCallback(() => {
    grobidCancelledRef.current = true;
    setGrobidDocument(null);
    setGrobidError("");
    setGrobidLoading(false);
    grobidParsedPathRef.current = "";
  }, []);

  // ── Remap paths after a rename (queued batch entries / status keys) ─
  const remapPath = useCallback((oldPath: string, newPath: string) => {
    if (!oldPath || !newPath || oldPath === newPath) return;
    renamedPathsRef.current[oldPath] = newPath;
    grobidBatchQueueRef.current = grobidBatchQueueRef.current.map(p => (p === oldPath ? newPath : p));
    setGrobidStatusMap(prev => {
      if (!(oldPath in prev)) return prev;
      const next = { ...prev };
      next[newPath] = next[oldPath];
      delete next[oldPath];
      return next;
    });
  }, []);

  return {
    grobidLoading, setGrobidLoading,
    grobidDocument, setGrobidDocument,
    grobidError, setGrobidError,
    grobidStatusMap, setGrobidStatusMap,
    hydrationTick,
    grobidParsedPathRef,
    grobidCancelledRef,
    grobidBatchRunningRef,
    grobidBatchQueueRef,
    triggerGrobidParse,
    triggerGrobidStructureOnly,
    handleClearGrobidCacheAndReparse,
    handleClearMetadataAndReparse,
    processGrobidBatch,
    crossValidateGrobidMeta,
    startGrobidBatch,
    remapPath,
    clearGrobidState,
  };
}
