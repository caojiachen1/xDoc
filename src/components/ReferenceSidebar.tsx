import { useState, useEffect, useCallback, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  BookOpen,
  FileText,
  Users,
  Calendar,
  Hash,
  ExternalLink,
  RefreshCw,
  ChevronDown,
  ChevronRight,
  Library,
  Loader2,
  AlertCircle,
  Globe,
  Building2,
  Tag,
  ListTree,
  Image,
  Table,
  Trash2,
  Download,
} from "lucide-react";
import { resolveDoi, searchByTitle } from "../utils/crossrefResolver";
import { lookupJournalRanking, type JournalRanking } from "../utils/paperDb";
import { renderLatexToHtml } from "../utils/latex";
import type { PaperInfo } from "./HomePage";
import type { PaperMetadata } from "../utils/pdfMetadata";

// ── Module-level caches (persist across component remounts) ────────────────
const _globalRankingCache = new Map<string, JournalRanking | null>();
const _globalRankingLookedUp = new Set<string>();
const _globalAutoEnriched = new Map<string, Set<number>>(); // keyed by documentPath

// ── Grobid output interfaces (matching Rust backend) ────────────────────────
interface GrobidAuthorOutput {
  first_name: string | null;
  middle_name: string | null;
  last_name: string | null;
  full_name: string | null;
  email: string | null;
  affiliation: string | null;
  identifier: string | null;
}
interface GrobidDateOutput {
  year: string | null;
  month: string | null;
  day: string | null;
  raw: string | null;
}
interface GrobidVenueOutput {
  name: string | null;
  volume: string | null;
  issue: string | null;
  pages: string | null;
  publisher: string | null;
}
interface GrobidFundingOutput {
  funder: string | null;
  grant_number: string | null;
  statement: string;
}
interface GrobidMetadataOutput {
  title: string | null;
  authors: GrobidAuthorOutput[];
  abstract_text: string | null;
  date: GrobidDateOutput | null;
  doi: string | null;
  venue: GrobidVenueOutput | null;
  keywords: string[];
  affiliations?: string[];
  funding?: GrobidFundingOutput[];
  acknowledgements?: string | null;
  license?: string | null;
  data_availability?: string | null;
  author_contributions?: string | null;
  conflicts?: string | null;
}
interface GrobidSectionOutput {
  title: string | null;
  level: number;
  content: string;
}
interface GrobidFigureOutput {
  id: string | null;
  caption: string | null;
  description: string | null;
}
interface GrobidTableOutput {
  id: string | null;
  caption: string | null;
  content: string | null;
}
interface GrobidRefRankingCache {
  journal: string;
  zone: number;
  is_top: boolean;
  is_oa: boolean;
}
interface GrobidRefOutput {
  id: string | null;
  title: string | null;
  authors: string[];
  year: string | null;
  month: string | null;
  day: string | null;
  date_raw: string | null;
  venue: string | null;
  volume: string | null;
  issue: string | null;
  pages: string | null;
  publisher: string | null;
  doi: string | null;
  raw: string | null;
  pmid?: string | null;
  arxiv?: string | null;
  url?: string | null;
  editor?: string | null;
  institution?: string | null;
  patent_number?: string | null;
  citation_count?: number;
  cited_by?: string[];
  // Cached enrichment fields
  crossref_journal?: string | null;
  crossref_abstract?: string | null;
  crossref_doi?: string | null;
  crossref_url?: string | null;
  crossref_authors?: string[] | null;
  crossref_date?: string | null;
  ranking?: GrobidRefRankingCache | null;
}
interface GrobidEquationOutput {
  id: string | null;
  content: string;
  description: string | null;
}
interface GrobidDocumentOutput {
  metadata: GrobidMetadataOutput;
  sections: GrobidSectionOutput[];
  figures: GrobidFigureOutput[];
  tables: GrobidTableOutput[];
  equations: GrobidEquationOutput[];
  structure_coordinates?: GrobidStructureCoordinate[];
  references: GrobidRefOutput[];
}

interface GrobidStructureCoordinate {
  kind: string;
  index: number;
  page: number;
  bbox: [number, number, number, number];
}

// ── Legacy GrobidReference (from old API, kept for CrossRef enrichment) ──────
interface GrobidReference {
  title: string | null;
  authors: string[];
  year: string | null;
  journal: string | null;
  volume: string | null;
  issue: string | null;
  pages: string | null;
  doi: string | null;
  publisher: string | null;
  url: string | null;
  raw_text: string | null;
  citation_count?: number;
  cited_by?: string[];
}

interface EnrichedReference extends GrobidReference {
  pmid?: string | null;
  arxiv?: string | null;
  editor?: string | null;
  institution?: string | null;
  patent_number?: string | null;
  crossrefTitle?: string;
  crossrefAbstract?: string;
  crossrefDoi?: string;
  crossrefUrl?: string;
  crossrefAuthors?: string[];
  crossrefJournal?: string;
  crossrefDate?: string;
  enriching?: boolean;
  enriched?: boolean;
  expanded?: boolean;
  ranking?: JournalRanking | null;
  rankingLoading?: boolean;
}

type SidebarTab = "info" | "references" | "structure";

interface ReferenceSidebarProps {
  paper: PaperInfo | null;
  documentPath: string;
  width?: number;
  grobidDocument: GrobidDocumentOutput | null;
  grobidLoading: boolean;
  grobidError: string;
  onReparse?: () => void;
  onReparseStructure?: () => void;
  onClearCacheAndReparse?: () => void;
  onClearMetadata?: () => void;
  onExtractMetadata?: (paperId: string, force: boolean) => void;
  metadataExtracting?: boolean;
  onOpenPage?: (pageIndex: number) => void;
}

function downloadText(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function bibEscape(value: string): string {
  return value.replace(/([&%#_])/g, "\\$1");
}

function toBibtex(refs: GrobidRefOutput[]): string {
  const entries = refs.map((ref, idx) => {
    const key = (ref.id || `ref${idx + 1}`).replace(/[^A-Za-z0-9_:-]/g, "");
    const fields: string[] = [];
    const add = (name: string, value: string | null | undefined, escape = true) => {
      if (!value || !value.trim()) return;
      fields.push(`  ${name} = {${escape ? bibEscape(value.trim()) : value.trim()}}`);
    };
    add("title", ref.title);
    add("author", ref.authors.join(" and "));
    add("year", ref.year);
    add("journal", ref.venue);
    add("volume", ref.volume);
    add("number", ref.issue);
    add("pages", ref.pages);
    add("publisher", ref.publisher);
    add("doi", ref.doi, false);
    add("url", ref.url, false);
    add("editor", ref.editor);
    const notes = [
      ref.pmid && `PMID: ${ref.pmid}`,
      ref.arxiv && `arXiv: ${ref.arxiv}`,
    ].filter(Boolean).join("; ");
    add("note", notes);
    const type = ref.institution ? "phdthesis" : (ref.venue ? "article" : "misc");
    if (type === "phdthesis") {
      add("school", ref.institution);
    }
    return `@${type}{${key},\n${fields.join(",\n")}\n}`;
  });
  return entries.join("\n\n") + "\n";
}

function xmlEscape(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function toTei(doc: GrobidDocumentOutput): string {
  const meta = doc.metadata;
  const title = meta.title || "Untitled";
  const authors = meta.authors
    .map(a => a.full_name || [a.first_name, a.last_name].filter(Boolean).join(" "))
    .filter(Boolean)
    .map(name => `        <author>${xmlEscape(name)}</author>`)
    .join("\n");
  const sections = doc.sections.map(sec => {
    const head = sec.title ? `        <head>${xmlEscape(sec.title)}</head>\n` : "";
    const body = sec.content ? `        <p>${xmlEscape(sec.content)}</p>\n` : "";
    return `      <div n="level${sec.level}">\n${head}${body}      </div>`;
  }).join("\n");
  const figures = doc.figures.map((fig, idx) => {
    const head = fig.caption || fig.description || `Figure ${idx + 1}`;
    return `      <figure xml:id="${xmlEscape(fig.id || `fig_${idx + 1}`)}">\n        <head>${xmlEscape(head)}</head>\n      </figure>`;
  }).join("\n");
  const tables = doc.tables.map((tbl, idx) => {
    const head = tbl.caption || `Table ${idx + 1}`;
    return `      <table xml:id="${xmlEscape(tbl.id || `tab_${idx + 1}`)}">\n        <head>${xmlEscape(head)}</head>\n      </table>`;
  }).join("\n");
  const refs = doc.references.map((ref, idx) => {
    const title = ref.title || ref.raw || `Reference ${idx + 1}`;
    const author = ref.authors.length > 0 ? `\n          <author>${xmlEscape(ref.authors.join("; "))}</author>` : "";
    const date = ref.year ? `\n          <date when="${xmlEscape(ref.year)}">${xmlEscape(ref.year)}</date>` : "";
    return `      <bibl xml:id="${xmlEscape(ref.id || `ref_${idx + 1}`)}">\n        <title>${xmlEscape(title)}</title>${author}${date}\n      </bibl>`;
  }).join("\n");
  return `<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader>
    <fileDesc>
      <titleStmt>
        <title>${xmlEscape(title)}</title>
${authors}
      </titleStmt>
      <publicationStmt><p>Generated by xDoc</p></publicationStmt>
      <sourceDesc><p>${xmlEscape(meta.doi ? `DOI: ${meta.doi}` : "Parsed PDF")}</p></sourceDesc>
    </fileDesc>
  </teiHeader>
  <text>
    <body>
      <div>
${sections}
${figures}
${tables}
      </div>
    </body>
    <back>
      <listBibl>
${refs}
      </listBibl>
    </back>
  </text>
</TEI>
`;
}

export default function ReferenceSidebar({
  paper,
  documentPath: _documentPath,
  width,
  grobidDocument,
  grobidLoading,
  grobidError,
  onReparse,
  onReparseStructure,
  onClearCacheAndReparse,
  onClearMetadata,
  onExtractMetadata,
  metadataExtracting,
  onOpenPage,
}: ReferenceSidebarProps) {
  const [activeTab, setActiveTab] = useState<SidebarTab>("info");
  const [references, setReferences] = useState<EnrichedReference[]>([]);
  const [enrichingCount, setEnrichingCount] = useState(0);
  const [expandedSection, setExpandedSection] = useState<number | null>(null);
  const abortRef = useRef(false);

  const metadata: PaperMetadata | undefined = paper?.metadata;
  const grobidMeta = grobidDocument?.metadata;

  // CJK detection helper — same logic as useGrobid / pdfMetadata
  const hasCJK = useCallback((s: string | undefined | null) =>
    !!s && /[\u4e00-\u9fff\u3040-\u309f\u30a0-\u30ff\uac00-\ud7af]/.test(s), []);

  const isCJKPaper = useCallback(() => {
    if (!paper) return false;
    return hasCJK(paper.name)
      || hasCJK(paper.metadata?.title)
      || hasCJK(paper.metadata?.abstract)
      || (paper.metadata?.authors?.some(a => hasCJK(a)) ?? false)
      || (paper.metadata?.keywords?.some(k => hasCJK(k)) ?? false);
  }, [paper, hasCJK]);

  // Convert GrobidRefOutput to EnrichedReference, loading cached enrichment
  useEffect(() => {
    if (!grobidDocument) {
      setReferences([]);
      return;
    }
    const refs: EnrichedReference[] = grobidDocument.references.map((r) => {
      const hasCachedEnrichment = !!(r.crossref_journal || r.crossref_doi || r.crossref_authors);
      const hasCachedRanking = !!r.ranking;
      // Strip "Abstract" prefix from abstract text
      let abstractText = r.crossref_abstract || null;
      if (abstractText) {
        abstractText = abstractText.replace(/^(Abstract|ABSTRACT|摘要)\s*[:\-—]?\s*/i, "").trim() || null;
      }
      return {
        title: r.title,
        authors: r.authors,
        year: r.year,
        journal: r.venue,
        volume: r.volume,
        issue: r.issue,
        pages: r.pages,
        doi: r.doi,
        publisher: r.publisher,
        url: r.url || r.crossref_url || null,
        raw_text: r.raw,
        pmid: r.pmid ?? null,
        arxiv: r.arxiv ?? null,
        editor: r.editor ?? null,
        institution: r.institution ?? null,
        patent_number: r.patent_number ?? null,
        citation_count: r.citation_count ?? 0,
        cited_by: r.cited_by ?? [],
        expanded: false,
        // Load cached enrichment
        crossrefTitle: hasCachedEnrichment ? (r.title ?? undefined) : undefined,
        crossrefAbstract: abstractText || undefined,
        crossrefDoi: r.crossref_doi || undefined,
        crossrefUrl: r.crossref_url || undefined,
        crossrefAuthors: r.crossref_authors || undefined,
        crossrefJournal: r.crossref_journal || undefined,
        crossrefDate: r.crossref_date || undefined,
        enriched: hasCachedEnrichment,
        // Load cached ranking
        ranking: hasCachedRanking
          ? { journal: r.ranking!.journal, zone: r.ranking!.zone, is_top: r.ranking!.is_top, is_oa: r.ranking!.is_oa }
          : undefined,
      };
    });
    setReferences(refs);
  }, [grobidDocument]);

  // Helper: save enrichment data to the backend JSON cache
  const saveRefEnrichment = useCallback(
    async (index: number, ref: EnrichedReference) => {
      if (!_documentPath) return;
      try {
        await invoke("grobid_save_ref_enrichment", {
          filePath: _documentPath,
          refIndex: index,
          crossrefJournal: ref.crossrefJournal || null,
          crossrefAbstract: ref.crossrefAbstract || null,
          crossrefDoi: ref.crossrefDoi || null,
          crossrefUrl: ref.crossrefUrl || null,
          crossrefAuthors: ref.crossrefAuthors || null,
          crossrefDate: ref.crossrefDate || null,
          rankingJournal: ref.ranking?.journal || null,
          rankingZone: ref.ranking?.zone ?? null,
          rankingIsTop: ref.ranking?.is_top ?? null,
          rankingIsOa: ref.ranking?.is_oa ?? null,
        });
      } catch (e) {
        console.warn("[RefSidebar] save enrichment failed:", e);
      }
    },
    [_documentPath]
  );

  // Refresh a single reference: CrossRef + ranking lookup + save
  const refreshReference = useCallback(
    async (index: number) => {
      const ref = references[index];
      if (!ref || ref.enriching) return;

      setReferences((prev) => {
        const next = [...prev];
        next[index] = { ...next[index], enriching: true, rankingLoading: true };
        return next;
      });

      try {
        // CrossRef lookup
        let crossrefData: Partial<PaperMetadata> | null = null;
        if (ref.doi || ref.crossrefDoi) {
          crossrefData = await resolveDoi(ref.doi || ref.crossrefDoi || "");
        }
        if (!crossrefData && ref.title) {
          crossrefData = await searchByTitle(ref.title);
        }

        // Strip "Abstract" prefix
        let abstractText = crossrefData?.abstract || ref.crossrefAbstract;
        if (abstractText) {
          abstractText = abstractText.replace(/^(Abstract|ABSTRACT|摘要)\s*[:\-—]?\s*/i, "").trim() || abstractText;
        }

        // Update reference with CrossRef data
        const updated: EnrichedReference = {
          ...ref,
          enriching: false,
          enriched: true,
          crossrefTitle: crossrefData?.title || ref.crossrefTitle,
          crossrefAbstract: abstractText || undefined,
          crossrefDoi: crossrefData?.doi || ref.crossrefDoi,
          crossrefUrl: crossrefData?.url || ref.crossrefUrl,
          crossrefAuthors: crossrefData?.authors || ref.crossrefAuthors,
          crossrefJournal: crossrefData?.journal || ref.crossrefJournal,
          crossrefDate: crossrefData?.date || ref.crossrefDate,
        };

        // Ranking lookup
        const journal = crossrefData?.journal || ref.crossrefJournal || ref.journal;
        if (journal) {
          const lookupKey = journal.toLowerCase().trim();
          rankingLookedUpRef.current.delete(lookupKey);
          rankingCacheRef.current.delete(journal);
          try {
            const ranking = await lookupJournalRanking(journal);
            rankingCacheRef.current.set(journal, ranking);
            rankingLookedUpRef.current.add(lookupKey);
            updated.ranking = ranking ?? null;
            updated.rankingLoading = false;
          } catch {
            updated.rankingLoading = false;
          }
        } else {
          updated.rankingLoading = false;
        }

        setReferences((prev) => {
          const next = [...prev];
          if (next[index]) next[index] = updated;
          return next;
        });

        // Save to cache
        await saveRefEnrichment(index, updated);
      } catch {
        setReferences((prev) => {
          const next = [...prev];
          if (next[index]) next[index] = { ...next[index], enriching: false, rankingLoading: false };
          return next;
        });
      }
    },
    [references, saveRefEnrichment]
  );

  // Refresh all incomplete references (CrossRef + ranking + save)
  const refreshAllIncomplete = useCallback(async () => {
    for (let i = 0; i < references.length; i++) {
      if (abortRef.current) break;
      const ref = references[i];
      if (!ref.enriched || !ref.ranking) {
        await refreshReference(i);
      }
    }
  }, [references, refreshReference]);

  // Toggle reference expansion
  const toggleExpand = (index: number) => {
    setReferences((prev) => {
      const next = [...prev];
      next[index] = { ...next[index], expanded: !next[index].expanded };
      return next;
    });
  };

  // ── Journal ranking lookup ──────────────────────────────────────────────────
  // Use module-level caches that persist across component remounts
  const rankingCacheRef = useRef(_globalRankingCache);
  const rankingLookedUpRef = useRef(_globalRankingLookedUp);
  // Per-document auto-enriched tracking (persists across remounts)
  const docKey = _documentPath || "";
  if (!_globalAutoEnriched.has(docKey)) _globalAutoEnriched.set(docKey, new Set());
  const autoEnrichedForRankingRef = useRef(_globalAutoEnriched.get(docKey)!);

  // Lookup rankings when references or their CrossRef journals change.
  // For refs without a ranking, auto-call CrossRef to get journal info, then re-query.
  useEffect(() => {
    if (references.length === 0) return;
    let cancelled = false;

    const lookupAll = async () => {
      for (let i = 0; i < references.length; i++) {
        if (cancelled) break;
        const ref = references[i];

        const journal = ref.crossrefJournal || ref.journal;

        // ── Step 1: If we have a journal, try direct ranking lookup ──
        if (journal) {
          const lookupKey = journal.toLowerCase().trim();
          if (!rankingLookedUpRef.current.has(lookupKey)) {
            // Check in-memory cache first
            if (rankingCacheRef.current.has(journal)) {
              const cached = rankingCacheRef.current.get(journal);
              rankingLookedUpRef.current.add(lookupKey);
              setReferences((prev) => {
                const next = [...prev];
                if (next[i]) next[i] = { ...next[i], ranking: cached ?? null };
                return next;
              });
              // Save ranking to backend cache
              if (cached) {
                saveRefEnrichment(i, { ...ref, ranking: cached ?? undefined });
              }
            } else {
              // Query ranking
              setReferences((prev) => {
                const next = [...prev];
                if (next[i]) next[i] = { ...next[i], rankingLoading: true };
                return next;
              });
              try {
                const result = await lookupJournalRanking(journal);
                rankingCacheRef.current.set(journal, result);
                rankingLookedUpRef.current.add(lookupKey);
                if (!cancelled) {
                  setReferences((prev) => {
                    const next = [...prev];
                    if (next[i]) next[i] = { ...next[i], ranking: result, rankingLoading: false };
                    return next;
                  });
                  // Save ranking to backend cache
                  if (result) {
                    saveRefEnrichment(i, { ...ref, ranking: result ?? undefined, rankingLoading: false });
                  }
                }
              } catch {
                rankingCacheRef.current.set(journal, null);
                rankingLookedUpRef.current.add(lookupKey);
                if (!cancelled) {
                  setReferences((prev) => {
                    const next = [...prev];
                    if (next[i]) next[i] = { ...next[i], ranking: null, rankingLoading: false };
                    return next;
                  });
                }
              }
            }
          }
        }

        // ── Step 2: If still no ranking, auto-enrich via CrossRef title search ──
        if (cancelled) break;
        // Re-read current ref from state snapshot
        const currentRef = references[i];
        const hasRanking = currentRef.ranking !== undefined && currentRef.ranking !== null;
        const alreadyAutoEnriched = autoEnrichedForRankingRef.current.has(i);
        const hasTitle = currentRef.title && currentRef.title.length > 5;

        if (!hasRanking && !alreadyAutoEnriched && hasTitle && !currentRef.enriching) {
          autoEnrichedForRankingRef.current.add(i);

          // Mark as enriching
          setReferences((prev) => {
            const next = [...prev];
            if (next[i]) next[i] = { ...next[i], enriching: true };
            return next;
          });
          setEnrichingCount((c) => c + 1);

          try {
            // Try DOI first, then title search
            let crossrefData: Partial<PaperMetadata> | null = null;
            if (currentRef.doi) {
              crossrefData = await resolveDoi(currentRef.doi);
            }
            if (!crossrefData && currentRef.title) {
              crossrefData = await searchByTitle(currentRef.title);
            }

            if (crossrefData && !cancelled) {
              // Strip "Abstract" prefix
              let autoAbstract = crossrefData?.abstract;
              if (autoAbstract) {
                autoAbstract = autoAbstract.replace(/^(Abstract|ABSTRACT|摘要)\s*[:\-—]?\s*/i, "").trim() || autoAbstract;
              }

              // Build the updated reference for saving
              const updatedRef: EnrichedReference = {
                ...currentRef,
                enriching: false,
                enriched: true,
                crossrefTitle: crossrefData?.title || currentRef.crossrefTitle,
                crossrefAbstract: autoAbstract || currentRef.crossrefAbstract,
                crossrefDoi: crossrefData?.doi || currentRef.crossrefDoi,
                crossrefUrl: crossrefData?.url || currentRef.crossrefUrl,
                crossrefAuthors: crossrefData?.authors || currentRef.crossrefAuthors,
                crossrefJournal: crossrefData?.journal || currentRef.crossrefJournal,
                crossrefDate: crossrefData?.date || currentRef.crossrefDate,
              };

              // Update ref with CrossRef data
              setReferences((prev) => {
                const next = [...prev];
                if (next[i]) next[i] = updatedRef;
                return next;
              });

              // If CrossRef gave us a journal, look up ranking
              const newJournal = crossrefData.journal;
              if (newJournal) {
                const newLookupKey = newJournal.toLowerCase().trim();
                if (!rankingLookedUpRef.current.has(newLookupKey)) {
                  try {
                    const ranking = await lookupJournalRanking(newJournal);
                    rankingCacheRef.current.set(newJournal, ranking);
                    rankingLookedUpRef.current.add(newLookupKey);
                    updatedRef.ranking = ranking ?? null;
                    if (!cancelled) {
                      setReferences((prev) => {
                        const next = [...prev];
                        if (next[i]) next[i] = { ...next[i], ranking };
                        return next;
                      });
                    }
                  } catch {
                    // ranking lookup failure is non-fatal
                  }
                }
              }

              // Save to backend cache
              saveRefEnrichment(i, updatedRef);
            } else if (!cancelled) {
              // CrossRef returned nothing — just clear enriching state
              setReferences((prev) => {
                const next = [...prev];
                if (next[i]) next[i] = { ...next[i], enriching: false, enriched: true };
                return next;
              });
            }
          } catch {
            if (!cancelled) {
              setReferences((prev) => {
                const next = [...prev];
                if (next[i]) next[i] = { ...next[i], enriching: false, enriched: true };
                return next;
              });
            }
          } finally {
            setEnrichingCount((c) => c - 1);
          }
        }
      }
    };

    lookupAll();
    return () => { cancelled = true; };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [references.map(r => `${r.crossrefJournal || r.journal}|${r.enriched}|${r.ranking !== undefined && r.ranking !== null}`).join(","), saveRefEnrichment]);

  const zoneLabel = (zone: number) => {
    const map: Record<number, string> = { 1: "一区", 2: "二区", 3: "三区", 4: "四区" };
    return map[zone] || `${zone}区`;
  };

  const renderRankingBadges = (ref: EnrichedReference, index: number) => {
    if (ref.rankingLoading) {
      return <RefreshCw size={11} className="spin" style={{ color: "#6cb4ee", marginLeft: 4 }} />;
    }
    if (ref.ranking) {
      const r = ref.ranking;
      return (
        <span className="ref-ranking-badges">
          <span className={`ranking-badge zone-${r.zone}`}>{zoneLabel(r.zone)}</span>
          {r.is_top && <span className="ranking-badge top-badge">Top</span>}
          {r.is_oa && <span className="ranking-badge oa-badge">OA</span>}
        </span>
      );
    }
    // No ranking — show a refresh icon button
    const hasJournal = ref.crossrefJournal || ref.journal;
    const hasDoi = ref.crossrefDoi || ref.doi;
    if (ref.enriched || hasJournal || hasDoi) {
      return (
        <span
          title="刷新（CrossRef + 分区）"
          style={{ cursor: "pointer", marginLeft: 4, display: "inline-flex", alignItems: "center" }}
          onClick={(e) => {
            e.stopPropagation();
            refreshReference(index);
          }}
        >
          <RefreshCw size={10} style={{ opacity: 0.5, color: "#999" }} />
        </span>
      );
    }
    return null;
  };

  const formatAuthors = (authors: string[], max = 3): string => {
    if (authors.length === 0) return "";
    if (authors.length <= max) return authors.join(", ");
    return `${authors.slice(0, max).join(", ")} 等`;
  };

  const formatGrobidAuthors = (authors: GrobidAuthorOutput[]): string => {
    const names = authors
      .map((a) => a.full_name || [a.first_name, a.middle_name, a.last_name].filter(Boolean).join(" "))
      .filter(Boolean);
    if (names.length === 0) return "";
    if (names.length <= 3) return names.join(", ");
    return `${names.slice(0, 3).join(", ")} 等 (${names.length}人)`;
  };

  const displayTitle = (ref: EnrichedReference): string => {
    return ref.crossrefTitle || ref.title || ref.raw_text?.slice(0, 80) || "未知标题";
  };

  const displayAuthors = (ref: EnrichedReference): string[] => {
    return ref.crossrefAuthors && ref.crossrefAuthors.length > 0
      ? ref.crossrefAuthors
      : ref.authors;
  };

  const displayJournal = (ref: EnrichedReference): string | null => {
    return ref.crossrefJournal || ref.journal;
  };

  // Strip leading "Abstract"/"摘要" label from abstract text
  const cleanAbstract = (text: string): string => {
    return text.replace(/^(?:Abstract|ABSTRACT|abstract|\u6458\u8981)[.\s:\uFF1A\u2014\-]*/, "").trim();
  };

  // ── Render helpers ────────────────────────────────────────────────────────
  const renderInfoTab = () => {
    const cjk = isCJKPaper();
    const hasGrobidMeta = grobidMeta && (grobidMeta.title || grobidMeta.authors.length > 0 || grobidMeta.abstract_text);
    const hasPaperMeta = metadata && (metadata.title || (metadata.authors && metadata.authors.length > 0) || metadata.abstract);

    // CJK buttons use metadataExtracting state; non-CJK uses grobidLoading
    const cjkBusy = !!metadataExtracting;
    const nonCjkBusy = grobidLoading;

    const reparseButton = cjk
      ? (onExtractMetadata && paper ? (
          <button
            className="ref-reparse-btn"
            onClick={() => onExtractMetadata(paper.id, true)}
            disabled={cjkBusy}
            title={"\u91CD\u65B0\u7528 OCR \u63D0\u53D6\u5143\u6570\u636E"}
          >
            <RefreshCw size={12} className={cjkBusy ? "spin" : ""} />
            {cjkBusy ? "\u63D0\u53D6\u4E2D\u2026" : "\u91CD\u65B0\u89E3\u6790"}
          </button>
        ) : null)
      : (onReparse ? (
          <button
            className="ref-reparse-btn"
            onClick={onReparse}
            disabled={nonCjkBusy}
            title={"\u91CD\u65B0\u7528 Grobid \u89E3\u6790\u5F53\u524D\u6587\u6863"}
          >
            <RefreshCw size={12} className={nonCjkBusy ? "spin" : ""} />
            {nonCjkBusy ? "\u89E3\u6790\u4E2D\u2026" : "\u91CD\u65B0\u89E3\u6790"}
          </button>
        ) : null);

    // Single clear cache button
    const clearCacheBtn = cjk
      ? (onClearMetadata ? (
          <button
            className="ref-reparse-btn ref-clear-btn"
            onClick={onClearMetadata}
            disabled={cjkBusy}
            title={"\u6E05\u9664\u5143\u6570\u636E\u7F13\u5B58\u5E76\u91CD\u65B0\u63D0\u53D6"}
          >
            <Trash2 size={11} />
            {"\u6E05\u9664\u7F13\u5B58"}
          </button>
        ) : null)
      : (onClearCacheAndReparse ? (
          <button
            className="ref-reparse-btn ref-clear-btn"
            onClick={onClearCacheAndReparse}
            disabled={nonCjkBusy}
            title={"\u5220\u9664 Grobid \u7F13\u5B58\u6587\u4EF6\u5E76\u91CD\u65B0\u5168\u91CF\u89E3\u6790"}
          >
            <Trash2 size={11} />
            {"\u6E05\u9664\u7F13\u5B58"}
          </button>
        ) : null);

    // CJK paper: prefer paper.metadata (from OCR pipeline), fall back to Grobid for missing fields
    if (cjk && hasPaperMeta) {
      return (
        <div className="ref-info-section">
          <div className="ref-action-row">
            {reparseButton}
            {clearCacheBtn}
          </div>
          {metadata.title && (
            <div className="ref-info-title">{metadata.title}</div>
          )}

          {metadata.authors && metadata.authors.length > 0 && (
            <div className="ref-info-field">
              <Users size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u4F5C\u8005"}</div>
                <div className="ref-info-text">{metadata.authors.join(", ")}</div>
              </div>
            </div>
          )}

          {metadata.abstract && (
            <div className="ref-info-field">
              <FileText size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u6458\u8981"}</div>
                <div className="ref-info-text ref-info-abstract" dangerouslySetInnerHTML={{ __html: renderLatexToHtml(cleanAbstract(metadata.abstract!)) }} />
              </div>
            </div>
          )}

          {metadata.keywords && metadata.keywords.length > 0 && (
            <div className="ref-info-field">
              <Tag size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u5173\u952E\u8BCD"}</div>
                <div className="ref-info-tags">
                  {metadata.keywords.map((kw, i) => (
                    <span key={i} className="ref-info-tag">{kw}</span>
                  ))}
                </div>
              </div>
            </div>
          )}

          {metadata.journal && (
            <div className="ref-info-field">
              <Building2 size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u671F\u520A/\u4F1A\u8BAE"}</div>
                <div className="ref-info-text">{metadata.journal}</div>
              </div>
            </div>
          )}

          {metadata.publisher && (
            <div className="ref-info-field">
              <Globe size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u51FA\u7248\u793E"}</div>
                <div className="ref-info-text">{metadata.publisher}</div>
              </div>
            </div>
          )}

          {metadata.date && (
            <div className="ref-info-field">
              <Calendar size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u65E5\u671F"}</div>
                <div className="ref-info-text">{metadata.date}</div>
              </div>
            </div>
          )}

          {(metadata.volume || metadata.issue || metadata.pages) && (
            <div className="ref-info-field">
              <Hash size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u5377/\u671F/\u9875"}</div>
                <div className="ref-info-text">
                  {[
                    metadata.volume && `Vol. ${metadata.volume}`,
                    metadata.issue && `No. ${metadata.issue}`,
                    metadata.pages && `pp. ${metadata.pages}`,
                  ]
                    .filter(Boolean)
                    .join(", ")}
                </div>
              </div>
            </div>
          )}

          {metadata.doi && (
            <div className="ref-info-field">
              <ExternalLink size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">DOI</div>
                <div className="ref-info-text">
                  <a href={`https://doi.org/${metadata.doi}`} target="_blank" rel="noopener noreferrer" className="ref-info-link">
                    {metadata.doi}
                  </a>
                </div>
              </div>
            </div>
          )}
        </div>
      );
    }

    // Non-CJK paper (or CJK without paper.metadata): use Grobid metadata
    if (hasGrobidMeta) {
      return (
        <div className="ref-info-section">
          <div className="ref-action-row">
            {reparseButton}
            {clearCacheBtn}
          </div>
          {grobidMeta.title && (
            <div className="ref-info-title">{grobidMeta.title}</div>
          )}

          {grobidMeta.authors.length > 0 && (
            <div className="ref-info-field">
              <Users size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u4F5C\u8005"}</div>
                <div className="ref-info-text">
                  {formatGrobidAuthors(grobidMeta.authors)}
                </div>
              </div>
            </div>
          )}

          {grobidMeta.abstract_text && (
            <div className="ref-info-field">
              <FileText size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u6458\u8981"}</div>
                <div className="ref-info-text ref-info-abstract" dangerouslySetInnerHTML={{ __html: renderLatexToHtml(cleanAbstract(grobidMeta.abstract_text!)) }} />
              </div>
            </div>
          )}

          {grobidMeta.venue?.name && (
            <div className="ref-info-field">
              <Building2 size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u671F\u520A/\u4F1A\u8BAE"}</div>
                <div className="ref-info-text">{grobidMeta.venue.name}</div>
              </div>
            </div>
          )}

          {grobidMeta.venue?.publisher && (
            <div className="ref-info-field">
              <Globe size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u51FA\u7248\u793E"}</div>
                <div className="ref-info-text">{grobidMeta.venue.publisher}</div>
              </div>
            </div>
          )}

          {grobidMeta.date && (
            <div className="ref-info-field">
              <Calendar size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u65E5\u671F"}</div>
                <div className="ref-info-text">
                  {[grobidMeta.date.year, grobidMeta.date.month, grobidMeta.date.day]
                    .filter(Boolean)
                    .join("-") || grobidMeta.date.raw || ""}
                </div>
              </div>
            </div>
          )}

          {(grobidMeta.venue?.volume || grobidMeta.venue?.issue || grobidMeta.venue?.pages) && (
            <div className="ref-info-field">
              <Hash size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u5377/\u671F/\u9875"}</div>
                <div className="ref-info-text">
                  {[
                    grobidMeta.venue.volume && `Vol. ${grobidMeta.venue.volume}`,
                    grobidMeta.venue.issue && `No. ${grobidMeta.venue.issue}`,
                    grobidMeta.venue.pages && `pp. ${grobidMeta.venue.pages}`,
                  ]
                    .filter(Boolean)
                    .join(", ")}
                </div>
              </div>
            </div>
          )}

          {grobidMeta.doi && (
            <div className="ref-info-field">
              <ExternalLink size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">DOI</div>
                <div className="ref-info-text">
                  <a
                    href={`https://doi.org/${grobidMeta.doi}`}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="ref-info-link"
                  >
                    {grobidMeta.doi}
                  </a>
                </div>
              </div>
            </div>
          )}

          {grobidMeta.keywords.length > 0 && (
            <div className="ref-info-field">
              <Tag size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u5173\u952E\u8BCD"}</div>
                <div className="ref-info-tags">
                  {grobidMeta.keywords.map((kw, i) => (
                    <span key={i} className="ref-info-tag">{kw}</span>
                  ))}
                </div>
              </div>
            </div>
          )}

          {grobidMeta.affiliations && grobidMeta.affiliations.length > 0 && (
            <div className="ref-info-field">
              <Building2 size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u673A\u6784"}</div>
                <div className="ref-info-text">
                  {grobidMeta.affiliations.map((affiliation, i) => (
                    <div key={i}>{affiliation}</div>
                  ))}
                </div>
              </div>
            </div>
          )}

          {grobidMeta.funding && grobidMeta.funding.length > 0 && (
            <div className="ref-info-field">
              <Building2 size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">资助</div>
                <div className="ref-info-text">
                  {grobidMeta.funding.map((f, i) => (
                    <div key={i} title={f.statement} style={{ marginBottom: 3 }}>
                      {[f.funder, f.grant_number && `No. ${f.grant_number}`]
                        .filter(Boolean)
                        .join(" · ") || f.statement}
                    </div>
                  ))}
                </div>
              </div>
            </div>
          )}

          {[
            ["致谢", grobidMeta.acknowledgements],
            ["数据可用性", grobidMeta.data_availability],
            ["作者贡献", grobidMeta.author_contributions],
            ["利益冲突", grobidMeta.conflicts],
            ["许可", grobidMeta.license],
          ].map(([label, value]) =>
            value ? (
              <div className="ref-info-field" key={label as string}>
                <FileText size={13} className="ref-info-icon" />
                <div className="ref-info-value">
                  <div className="ref-info-label">{label as string}</div>
                  <div className="ref-info-text" style={{ fontSize: 12 }}>{value as string}</div>
                </div>
              </div>
            ) : null
          )}

          {/* Grobid author details with affiliations */}
          {grobidMeta.authors.some(a => a.affiliation || a.email || a.identifier) && (
            <div className="ref-info-field">
              <Users size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u4F5C\u8005\u8BE6\u60C5"}</div>
                <div className="ref-info-text" style={{ fontSize: 12 }}>
                  {grobidMeta.authors.map((a, i) => {
                    const name = a.full_name || [a.first_name, a.last_name].filter(Boolean).join(" ") || "\u672A\u77E5";
                    const parts = [name];
                    if (a.affiliation) parts.push(a.affiliation);
                    if (a.email) parts.push(a.email);
                    if (a.identifier) parts.push(`ORCID: ${a.identifier}`);
                    return <div key={i} style={{ marginBottom: 4 }}>{parts.join(" \u00B7 ")}</div>;
                  })}
                </div>
              </div>
            </div>
          )}
        </div>
      );
    }

    // Fallback to paper.metadata (non-CJK without Grobid)
    if (metadata) {
      return (
        <div className="ref-info-section">
          <div className="ref-action-row">
            {reparseButton}
            {clearCacheBtn}
          </div>
          {metadata.title && (
            <div className="ref-info-title">{metadata.title}</div>
          )}
          {metadata.authors && metadata.authors.length > 0 && (
            <div className="ref-info-field">
              <Users size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u4F5C\u8005"}</div>
                <div className="ref-info-text">{metadata.authors.join(", ")}</div>
              </div>
            </div>
          )}
          {metadata.abstract && (
            <div className="ref-info-field">
              <FileText size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u6458\u8981"}</div>
                <div className="ref-info-text ref-info-abstract" dangerouslySetInnerHTML={{ __html: renderLatexToHtml(cleanAbstract(metadata.abstract!)) }} />
              </div>
            </div>
          )}
          {metadata.journal && (
            <div className="ref-info-field">
              <Building2 size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">{"\u671F\u520A"}</div>
                <div className="ref-info-text">{metadata.journal}</div>
              </div>
            </div>
          )}
          {metadata.doi && (
            <div className="ref-info-field">
              <ExternalLink size={13} className="ref-info-icon" />
              <div className="ref-info-value">
                <div className="ref-info-label">DOI</div>
                <div className="ref-info-text">
                  <a href={`https://doi.org/${metadata.doi}`} target="_blank" rel="noopener noreferrer" className="ref-info-link">
                    {metadata.doi}
                  </a>
                </div>
              </div>
            </div>
          )}
        </div>
      );
    }

    return (
      <div className="ref-empty">
        <BookOpen size={28} style={{ opacity: 0.3, marginBottom: 8 }} />
        <div>{"\u7B49\u5F85\u89E3\u6790\u2026"}</div>
        <div className="ref-empty-hint">{"\u6253\u5F00 PDF \u540E\u81EA\u52A8\u63D0\u53D6\u6587\u732E\u4FE1\u606F"}</div>
        <div className="ref-action-row">
          {reparseButton}
          {clearCacheBtn}
        </div>
      </div>
    );
  };

  const renderReferencesTab = () => {
    const clearRefsBtn = onClearCacheAndReparse ? (
      <button
        className="ref-refs-btn ref-clear-btn"
        onClick={onClearCacheAndReparse}
        disabled={grobidLoading}
        title="删除缓存并重新提取参考文献"
      >
        <Trash2 size={11} />
        清除缓存
      </button>
    ) : null;

    return (
      <div className="ref-refs-section">
        {/* Toolbar */}
        <div className="ref-refs-toolbar">
          <span className="ref-refs-count">
            {references.length > 0
              ? `${references.length} 篇参考文献`
              : grobidLoading
              ? "解析中…"
              : "未提取"}
          </span>
          <div className="ref-refs-actions">
            {references.length > 0 && (
              <button
                className="ref-refs-btn"
                onClick={() => downloadText(
                  `${(paper?.name || "references").replace(/\.pdf$/i, "")}.bib`,
                  toBibtex(grobidDocument?.references || []),
                  "application/x-bibtex"
                )}
                title="导出参考文献为 BibTeX"
              >
                <Download size={12} />
                BibTeX
              </button>
            )}
            {clearRefsBtn}
            {references.length > 0 && (() => {
              const anyEnriching = references.some(r => r.enriching) || enrichingCount > 0;
              return (
                <button
                  className="ref-refs-btn"
                  onClick={refreshAllIncomplete}
                  disabled={anyEnriching}
                  title="刷新所有缺少信息的参考文献（CrossRef + 分区）"
                >
                  <RefreshCw size={12} className={anyEnriching ? "spin" : ""} />
                  {anyEnriching ? "刷新中…" : "刷新"}
                </button>
              );
            })()}
          </div>
        </div>

        {/* Loading state */}
        {grobidLoading && (
          <div className="ref-loading">
            <Loader2 size={20} className="spin" />
            <span>正在用 Grobid 解析参考文献…</span>
          </div>
        )}

        {/* Error state */}
        {grobidError && (
          <div className="ref-error">
            <AlertCircle size={14} />
            <span>{grobidError}</span>
          </div>
        )}

        {/* Empty state */}
        {!grobidLoading && references.length === 0 && !grobidError && (
          <div className="ref-empty">
            <Library size={28} style={{ opacity: 0.3, marginBottom: 8 }} />
            <div>暂无参考文献</div>
            <div className="ref-empty-hint">打开 PDF 后自动提取</div>
          </div>
        )}

        {/* Reference list */}
        <div className="ref-list">
          {references.map((ref, idx) => (
            <div key={idx} className={`ref-item ${ref.expanded ? "expanded" : ""}`}>
              <div className="ref-item-header" onClick={() => toggleExpand(idx)}>
                <span className="ref-item-index">{idx + 1}</span>
                <div className="ref-item-title">{displayTitle(ref)}</div>
                {ref.expanded ? (
                  <ChevronDown size={14} className="ref-item-chevron" />
                ) : (
                  <ChevronRight size={14} className="ref-item-chevron" />
                )}
              </div>

              {/* Compact info row */}
              <div className="ref-item-meta">
                {displayAuthors(ref).length > 0 && (
                  <span className="ref-item-authors">
                    {formatAuthors(displayAuthors(ref))}
                  </span>
                )}
                {ref.year && <span className="ref-item-year">{ref.year}</span>}
                {!!ref.citation_count && (
                  <span className="ref-item-citations" title={ref.cited_by?.join(", ")}>
                    引用 {ref.citation_count}
                  </span>
                )}
                {displayJournal(ref) && (
                  <span className="ref-item-journal">{displayJournal(ref)}</span>
                )}
                {renderRankingBadges(ref, idx)}
              </div>

              {/* Expanded details */}
              {ref.expanded && (
                <div className="ref-item-details">
                  {ref.crossrefAbstract && (
                    <div className="ref-detail-abstract">
                      <div className="ref-detail-label">摘要</div>
                      <div className="ref-detail-text">{ref.crossrefAbstract}</div>
                    </div>
                  )}

                  <div className="ref-detail-grid">
                    {(ref.crossrefDoi || ref.doi) && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">DOI</span>
                        <a
                          href={`https://doi.org/${ref.crossrefDoi || ref.doi}`}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="ref-info-link"
                        >
                          {ref.crossrefDoi || ref.doi}
                        </a>
                      </div>
                    )}
                    {(ref.volume || ref.issue) && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">卷/期</span>
                        <span>
                          {ref.volume && `Vol. ${ref.volume}`}
                          {ref.volume && ref.issue && " "}
                          {ref.issue && `No. ${ref.issue}`}
                        </span>
                      </div>
                    )}
                    {ref.pages && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">页码</span>
                        <span>{ref.pages}</span>
                      </div>
                    )}
                    {ref.publisher && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">出版社</span>
                        <span>{ref.publisher}</span>
                      </div>
                    )}
                    {ref.editor && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">编辑</span>
                        <span>{ref.editor}</span>
                      </div>
                    )}
                    {ref.institution && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">机构</span>
                        <span>{ref.institution}</span>
                      </div>
                    )}
                    {ref.patent_number && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">专利</span>
                        <span>{ref.patent_number}</span>
                      </div>
                    )}
                    {ref.pmid && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">PMID</span>
                        <a
                          href={`https://pubmed.ncbi.nlm.nih.gov/${ref.pmid}/`}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="ref-info-link"
                        >
                          {ref.pmid}
                        </a>
                      </div>
                    )}
                    {ref.arxiv && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">arXiv</span>
                        <a
                          href={`https://arxiv.org/abs/${ref.arxiv}`}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="ref-info-link"
                        >
                          {ref.arxiv}
                        </a>
                      </div>
                    )}
                    {ref.url && (
                      <div className="ref-detail-item">
                        <span className="ref-detail-label">URL</span>
                        <a
                          href={ref.url}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="ref-info-link"
                        >
                          {ref.url.length > 48 ? ref.url.slice(0, 48) + "…" : ref.url}
                        </a>
                      </div>
                    )}
                  </div>

                  {/* Refresh button for individual reference */}
                  <div style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 4 }}>
                    {ref.enriching ? (
                      <Loader2 size={11} className="spin" style={{ color: "#6cb4ee" }} />
                    ) : (
                      <span
                        title="刷新（CrossRef + 分区）"
                        style={{ cursor: "pointer", display: "inline-flex", alignItems: "center" }}
                        onClick={(e) => {
                          e.stopPropagation();
                          refreshReference(idx);
                        }}
                      >
                        <RefreshCw size={11} style={{ opacity: 0.5, color: "#999" }} />
                      </span>
                    )}
                  </div>

                  {/* Raw text fallback */}
                  {ref.raw_text && !ref.crossrefAbstract && (
                    <div className="ref-detail-raw">
                      <div className="ref-detail-label">原始文本</div>
                      <div className="ref-detail-text ref-detail-raw-text">
                        {ref.raw_text}
                      </div>
                    </div>
                  )}
                </div>
              )}
            </div>
          ))}
        </div>
      </div>
    );
  };

  const renderStructureTab = () => {
    // Structure-only re-parse button (does not re-parse references)
    const reparseStructBtn = onReparseStructure ? (
      <button
        className="ref-reparse-btn"
        onClick={onReparseStructure}
        disabled={grobidLoading}
        title="仅重新解析文档结构（章节/图片/表格），不重新解析参考文献"
      >
        <RefreshCw size={12} className={grobidLoading ? "spin" : ""} />
        {grobidLoading ? "解析中…" : "重新解析结构"}
      </button>
    ) : null;

    const clearStructBtn = onClearCacheAndReparse ? (
      <button
        className="ref-reparse-btn ref-clear-btn"
        onClick={onClearCacheAndReparse}
        disabled={grobidLoading}
        title="删除缓存并重新解析文档结构"
      >
        <Trash2 size={11} />
        清除缓存
      </button>
    ) : null;

    if (!grobidDocument) {
      return (
        <div className="ref-empty">
          <ListTree size={28} style={{ opacity: 0.3, marginBottom: 8 }} />
          <div>等待解析…</div>
          <div className="ref-action-row">
            {reparseStructBtn}
            {clearStructBtn}
          </div>
        </div>
      );
    }

    const { sections, figures, tables, equations } = grobidDocument;
    const hasStructure = sections.length > 0 || figures.length > 0 || tables.length > 0 || (equations && equations.length > 0);
    const coordFor = (kind: string, index: number) =>
      grobidDocument.structure_coordinates?.find(c => c.kind === kind && c.index === index);
    const pageBadge = (kind: string, index: number) => {
      const coord = coordFor(kind, index);
      if (!coord || !onOpenPage) return null;
      return (
        <button
          className="structure-page-btn"
          title={`PDF 坐标 [${coord.bbox.map(n => n.toFixed(1)).join(", ")}]`}
          onClick={(e) => {
            e.stopPropagation();
            onOpenPage(coord.page);
          }}
        >
          p.{coord.page + 1}
        </button>
      );
    };

    if (!hasStructure) {
      return (
        <div className="ref-empty">
          <ListTree size={28} style={{ opacity: 0.3, marginBottom: 8 }} />
          <div>未检测到文档结构</div>
          <div className="ref-empty-hint">部分 PDF 可能无法提取完整结构</div>
          <div className="ref-action-row">
            {reparseStructBtn}
            {clearStructBtn}
          </div>
        </div>
      );
    }

    // Color palette for section depth levels
    const levelColors = ["#2196F3", "#4CAF50", "#FF9800", "#9C27B0", "#F44336", "#00BCD4"];
    const getLevelColor = (level: number) => levelColors[(level - 1) % levelColors.length];

    return (
      <div className="ref-refs-section">
        {/* Toolbar */}
        <div className="ref-refs-toolbar">
          <span className="ref-refs-count">
            {sections.length > 0 && `${sections.length} 章节`}
            {figures.length > 0 && ` · ${figures.length} 图片`}
            {tables.length > 0 && ` · ${tables.length} 表格`}
            {equations && equations.length > 0 && ` · ${equations.length} 公式`}
          </span>
          <div className="ref-refs-actions">
            <button
              className="ref-refs-btn"
              onClick={() => downloadText(
                `${(paper?.name || "document").replace(/\.pdf$/i, "")}.tei.xml`,
                toTei(grobidDocument),
                "application/xml"
              )}
              title="导出为 TEI XML"
            >
              <Download size={12} />
              TEI
            </button>
            {reparseStructBtn}
            {clearStructBtn}
          </div>
        </div>

        {/* Loading overlay */}
        {grobidLoading && (
          <div className="ref-loading">
            <Loader2 size={20} className="spin" />
            <span>正在重新解析文档结构…</span>
          </div>
        )}

        <div className="ref-list">
          {/* ── Document Structure Tree ── */}
          {sections.length > 0 && (
            <>
              <div className="structure-section-header">
                <ListTree size={13} />
                <span>章节结构</span>
              </div>
              {sections.map((sec, idx) => {
                const depth = Math.max(0, sec.level - 1);
                const color = getLevelColor(sec.level);
                return (
                  <div
                    key={`sec-${idx}`}
                    className={`structure-item ${expandedSection === idx ? "expanded" : ""}`}
                    style={{ paddingLeft: 8 + depth * 16 }}
                  >
                    <div
                      className="structure-item-header"
                      onClick={() => setExpandedSection(expandedSection === idx ? null : idx)}
                    >
                      {/* Depth indicator bar */}
                      <span
                        className="structure-level-bar"
                        style={{ backgroundColor: color }}
                      />
                      {/* Level badge */}
                      <span
                        className="structure-level-badge"
                        style={{ backgroundColor: color + "18", color, borderColor: color + "40" }}
                      >
                        H{sec.level}
                      </span>
                      {/* Section title */}
                      <div className="structure-item-title">
                        {sec.title || "未命名章节"}
                      </div>
                      {pageBadge("section", idx)}
                      {/* Expand chevron */}
                      {sec.content ? (
                        expandedSection === idx ? (
                          <ChevronDown size={14} className="ref-item-chevron" />
                        ) : (
                          <ChevronRight size={14} className="ref-item-chevron" />
                        )
                      ) : null}
                    </div>
                    {/* Expanded content preview */}
                    {expandedSection === idx && sec.content && (
                      <div className="structure-item-content" style={{ borderLeftColor: color + "40" }}>
                        <div className="structure-content-text">
                          {sec.content.length > 600 ? sec.content.slice(0, 600) + "…" : sec.content}
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
            </>
          )}

          {/* ── Figures ── */}
          {figures.length > 0 && (
            <>
              <div className="structure-section-header" style={{ marginTop: 12 }}>
                <Image size={13} />
                <span>图片 ({figures.length})</span>
              </div>
              {figures.map((fig, idx) => (
                <div key={`fig-${idx}`} className="structure-asset-item">
                  <span className="structure-asset-icon" style={{ backgroundColor: "#fff3e0", color: "#e65100" }}>
                    F
                  </span>
                  <span className="structure-asset-id">{fig.id || `图 ${idx + 1}`}</span>
                  <span className="structure-asset-caption">{fig.caption || fig.description || "无标题"}</span>
                  {pageBadge("figure", idx)}
                </div>
              ))}
            </>
          )}

          {/* ── Tables ── */}
          {tables.length > 0 && (
            <>
              <div className="structure-section-header" style={{ marginTop: 12 }}>
                <Table size={13} />
                <span>表格 ({tables.length})</span>
              </div>
              {tables.map((tbl, idx) => (
                <div key={`tbl-${idx}`} className="structure-asset-item">
                  <span className="structure-asset-icon" style={{ backgroundColor: "#e8f5e9", color: "#2e7d32" }}>
                    T
                  </span>
                  <span className="structure-asset-id">{tbl.id || `表 ${idx + 1}`}</span>
                  <span className="structure-asset-caption">{tbl.caption || "无标题"}</span>
                  {pageBadge("table", idx)}
                </div>
              ))}
            </>
          )}

          {/* ── Equations ── */}
          {equations && equations.length > 0 && (
            <>
              <div className="structure-section-header" style={{ marginTop: 12 }}>
                <Hash size={13} />
                <span>公式 ({equations.length})</span>
              </div>
              {equations.map((eq, idx) => (
                <div key={`eq-${idx}`} className="structure-asset-item">
                  <span className="structure-asset-icon" style={{ backgroundColor: "#ede7f6", color: "#4527a0" }}>
                    E
                  </span>
                  <span className="structure-asset-id">{eq.id || `式 ${idx + 1}`}</span>
                  <span className="structure-asset-caption">{eq.description || eq.content?.slice(0, 60) || "无描述"}</span>
                  {pageBadge("equation", idx)}
                </div>
              ))}
            </>
          )}
        </div>
      </div>
    );
  };

  return (
    <div className="ref-sidebar" style={width ? { width } : undefined}>
      {/* Header */}
      <div className="ref-sidebar-header">
        <div className="ref-sidebar-tabs">
          <button
            className={`ref-sidebar-tab ${activeTab === "info" ? "active" : ""}`}
            onClick={() => setActiveTab("info")}
          >
            <BookOpen size={13} />
            <span>文献信息</span>
          </button>
          <button
            className={`ref-sidebar-tab ${activeTab === "references" ? "active" : ""}`}
            onClick={() => setActiveTab("references")}
          >
            <Library size={13} />
            <span>参考文献</span>
            {references.length > 0 && (
              <span style={{ marginLeft: 4, fontSize: 10, opacity: 0.7 }}>
                ({references.length})
              </span>
            )}
          </button>
          <button
            className={`ref-sidebar-tab ${activeTab === "structure" ? "active" : ""}`}
            onClick={() => setActiveTab("structure")}
          >
            <ListTree size={13} />
            <span>结构</span>
          </button>
        </div>
      </div>

      {/* Content */}
      <div className="ref-sidebar-content">
        {activeTab === "info" && renderInfoTab()}
        {activeTab === "references" && renderReferencesTab()}
        {activeTab === "structure" && renderStructureTab()}
      </div>
    </div>
  );
}
