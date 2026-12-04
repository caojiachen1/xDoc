/**
 * useTabs — Tab system management (open, close, switch, reorder).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { TabInfo } from "../types";
import { HOME_TAB_ID } from "../types";
import type { PaperInfo } from "../components/HomePage";

export function useTabs(
  onDocumentChange: (path: string | null) => void,
  /** Returns the current pdf page index (0-based) from App state */
  getCurrentPageIndex: () => number,
) {
  const [tabs, setTabs] = useState<TabInfo[]>([{ id: HOME_TAB_ID, title: "主页", type: "home" }]);
  const [activeTabId, setActiveTabId] = useState(HOME_TAB_ID);
  const [dragTabId, setDragTabId] = useState<string | null>(null);
  const [dragOverTabId, setDragOverTabId] = useState<string | null>(null);
  const dragStartRef = useRef<{ x: number; y: number; tabId: string } | null>(null);
  const tabBarRef = useRef<HTMLDivElement>(null);
  const tabsRef = useRef(tabs);
  const tabSeqRef = useRef(0);
  useEffect(() => { tabsRef.current = tabs; }, [tabs]);

  const openPaperTab = useCallback((paper: PaperInfo, loadPageData: (path: string, page: number) => Promise<void>, triggerGrobid: (path: string) => void, modelLoaded: boolean, scoreThreshold: number) => {
    // Read through a ref: two clicks in the same tick would otherwise both
    // see the old tab list and open duplicate tabs for the same file.
    const currentTabs = tabsRef.current;
    const existingTab = currentTabs.find(t => t.type === "reader" && t.documentPath === paper.path);
    if (existingTab) {
      setActiveTabId(existingTab.id);
      onDocumentChange(paper.path);
      loadPageData(paper.path, 0);
      triggerGrobid(paper.path);
      return;
    }

    const pathParts = paper.path.replace(/\\/g, "/").split("/");
    const fileName = pathParts[pathParts.length - 1] || paper.name;
    const tabTitle = fileName.replace(/\.[^.]+$/, "");

    tabSeqRef.current++;
    const newTab: TabInfo = {
      id: `tab-${Date.now()}-${tabSeqRef.current}`,
      title: tabTitle,
      type: "reader",
      documentPath: paper.path,
    };

    tabsRef.current = [...currentTabs, newTab];
    setTabs(tabsRef.current);
    setActiveTabId(newTab.id);
    onDocumentChange(paper.path);

    if (paper.path.toLowerCase().endsWith(".pdf")) {
      loadPageData(paper.path, 0);
      if (modelLoaded) {
        invoke("prefetch_document", {
          filePath: paper.path,
          currentPage: 0,
          scoreThreshold,
        }).catch(() => { /* best-effort */ });
      }
      triggerGrobid(paper.path);
    }
  }, [tabs, onDocumentChange]);

  const closeTab = useCallback((tabId: string, clearDoc: () => void, loadPageData: (path: string, page: number) => Promise<void>, triggerGrobid: (path: string) => void, _modelLoaded: boolean, _scoreThreshold: number) => {
    const currentTabs = tabsRef.current;
    const idx = currentTabs.findIndex(t => t.id === tabId);
    if (idx === -1) return;
    const newTabs = currentTabs.filter(t => t.id !== tabId);
    tabsRef.current = newTabs;
    setTabs(newTabs);

    // Only the active tab's close changes what's displayed. Side effects live
    // outside the state updater so StrictMode double-rendering can't fire
    // duplicate loads.
    if (tabId === activeTabId) {
      const newActive = newTabs[Math.min(idx, newTabs.length - 1)];
      if (newActive) {
        setActiveTabId(newActive.id);
        if (newActive.type === "reader" && newActive.documentPath) {
          onDocumentChange(newActive.documentPath);
          loadPageData(newActive.documentPath, newActive.savedPageIndex ?? 0);
          triggerGrobid(newActive.documentPath);
        } else {
          onDocumentChange(null);
          clearDoc();
        }
      }
    }
  }, [tabs, activeTabId, onDocumentChange, getCurrentPageIndex]);

  const switchToTab = useCallback((tabId: string, clearDoc: () => void, loadPageData: (path: string, page: number) => Promise<void>, triggerGrobid: (path: string) => void) => {
    // Save current page of the outgoing tab before switching
    const currentPage = getCurrentPageIndex();
    tabsRef.current = tabsRef.current.map(t =>
      t.id === activeTabId ? { ...t, savedPageIndex: currentPage } : t
    );
    setTabs(tabsRef.current);

    setActiveTabId(tabId);
    const tab = tabsRef.current.find(t => t.id === tabId);
    if (!tab) return;
    if (tab.type === "reader" && tab.documentPath) {
      onDocumentChange(tab.documentPath);
      loadPageData(tab.documentPath, tab.savedPageIndex ?? 0);
      triggerGrobid(tab.documentPath);
    } else {
      onDocumentChange(null);
      clearDoc();
    }
  }, [tabs, activeTabId, onDocumentChange, getCurrentPageIndex]);

  const addHomeTab = useCallback((clearDoc: () => void) => {
    const withoutHome = tabsRef.current.filter(t => t.id !== HOME_TAB_ID);
    const homeTab: TabInfo = { id: HOME_TAB_ID, title: "主页", type: "home" };
    tabsRef.current = [...withoutHome, homeTab];
    setTabs(tabsRef.current);
    setActiveTabId(HOME_TAB_ID);
    onDocumentChange(null);
    clearDoc();
  }, [onDocumentChange]);

  return {
    tabs, setTabs,
    activeTabId, setActiveTabId,
    dragTabId, setDragTabId,
    dragOverTabId, setDragOverTabId,
    dragStartRef, tabBarRef,
    openPaperTab, closeTab, switchToTab, addHomeTab,
  };
}
