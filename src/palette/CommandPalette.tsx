import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Settings } from "lucide-react";
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";

const BAZAAR_PREFIX = /^bz(?:\s+(.*))?$/i;
const BAZAAR_PALETTE_LIMIT = 20;

export function CommandPalette() {
  const [search, setSearch] = useState("");
  const paletteOpen = useUiStore((s) => s.paletteOpen);
  const setPaletteOpen = useUiStore((s) => s.setPaletteOpen);
  const setSettingsOpen = useUiStore((s) => s.setSettingsOpen);
  const setSelectedBazaarProductId = useUiStore((s) => s.setSelectedBazaarProductId);

  const bazaarQuery = search.match(BAZAAR_PREFIX)?.[1] ?? null;
  const inBazaarMode = bazaarQuery !== null;

  const { data: bazaarResults } = useQuery({
    queryKey: ["palette-bazaar-search", bazaarQuery],
    queryFn: () => api.searchBazaar(bazaarQuery ?? "", BAZAAR_PALETTE_LIMIT),
    enabled: inBazaarMode,
  });

  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "k" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        setPaletteOpen(!paletteOpen);
      }
    }
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [paletteOpen, setPaletteOpen]);

  useEffect(() => {
    if (!paletteOpen) setSearch("");
  }, [paletteOpen]);

  function runCommand(action: () => void) {
    setPaletteOpen(false);
    action();
  }

  return (
    <CommandDialog open={paletteOpen} onOpenChange={setPaletteOpen}>
      <Command shouldFilter={!inBazaarMode}>
        <CommandInput
          placeholder="Type a command, or 'bz <item>' to jump to a bazaar product..."
          value={search}
          onValueChange={setSearch}
        />
        <CommandList>
          <CommandEmpty>No results found.</CommandEmpty>
          {!inBazaarMode && (
            <CommandGroup heading="General">
              <CommandItem onSelect={() => runCommand(() => setSettingsOpen(true))}>
                <Settings />
                <span>Settings</span>
              </CommandItem>
            </CommandGroup>
          )}
          {inBazaarMode && (
            <CommandGroup heading="Bazaar">
              {(bazaarResults ?? []).map((r) => (
                <CommandItem
                  key={r.product_id}
                  value={r.product_id}
                  onSelect={() => runCommand(() => setSelectedBazaarProductId(r.product_id))}
                >
                  <span>{r.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
        </CommandList>
      </Command>
    </CommandDialog>
  );
}
