// Config-driven registry of embedded external community tools (docs/SPEC.md
// §3.5, §8 M3b). Adding a new tool is one entry here -- panelRegistry.tsx
// and CommandPalette.tsx both derive their entries from this array, so
// neither needs a code change for a new tool, only a config change.
export interface ExternalToolRoute {
  /** Palette command word, e.g. "mut", "mutcalc", "greenhouse". Matched via
   * the palette's own fuzzy filter (no bespoke regex, unlike bz/recipe/wiki
   * -- these are fixed argument-less deep links, closer to "Settings" than
   * to "bz <item>"). */
  command: string;
  url: string;
  /** Shown in the palette's command list. */
  label: string;
}

export interface ExternalTool {
  /** Panel id, used in PANEL_REGISTRY and as the external-tool nav target's
   * panelId so the right panel instance reacts to a palette selection. */
  id: string;
  /** Panel tab title. */
  title: string;
  /** routes[0] is the panel's initial URL before any palette navigation. */
  routes: ExternalToolRoute[];
}

export const EXTERNAL_TOOLS: ExternalTool[] = [
  {
    id: "sky-mutations",
    title: "Sky Mutations",
    routes: [
      { command: "mut", url: "https://skymutations.eu/", label: "Mutation list" },
      {
        command: "mutcalc",
        url: "https://skymutations.eu/calculator",
        label: "Mutation calculator",
      },
      {
        command: "greenhouse",
        url: "https://skymutations.eu/greenhouse",
        label: "Greenhouse planner",
      },
    ],
  },
];
