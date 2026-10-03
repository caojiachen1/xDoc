/**
 * useSearch — Single-paper search dialog state management.
 *
 * Provides dialog open/close state; result navigation is inlined in App
 * (it needs the active tab's path, not just the dialog state).
 */
import { useCallback, useState } from "react";

export function useSearch(_loadPageData: (path: string, page: number) => void) {
  const [searchDialogOpen, setSearchDialogOpen] = useState(false);

  const openSearchDialog = useCallback(() => {
    setSearchDialogOpen(true);
  }, []);

  const closeSearchDialog = useCallback(() => {
    setSearchDialogOpen(false);
  }, []);

  return {
    searchDialogOpen,
    openSearchDialog,
    closeSearchDialog,
  };
}
