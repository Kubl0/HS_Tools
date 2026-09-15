// Builds the compact text summary sent as an extra system turn when the
// "attach my profile" toggle (docs/SPEC.md §6, §8 M5 5c) is on -- the model
// gets this without needing to call `get_profile` itself, and the same text
// doubles as the numeric validator's third allowed source
// (`numericValidator.ts`'s `profileContextText`). Mirrors the same fields
// `ProfilePanel.tsx` renders, just as plain text instead of a UI section.

import type { ProfileSummary } from "@/services/bindings";

function xp(value: number | null): string {
  return value === null ? "0" : Math.round(value).toString();
}

export function buildProfileContextText(profile: ProfileSummary): string {
  const lines: string[] = [];
  lines.push(
    `Player profile: ${profile.ign}${profile.cute_name ? ` (profile "${profile.cute_name}")` : ""}, data age ${profile.data_age_seconds}s.`,
  );

  lines.push(
    profile.skills
      ? `Skills XP -- Farming ${xp(profile.skills.farming.xp)}, Mining ${xp(profile.skills.mining.xp)}, Combat ${xp(profile.skills.combat.xp)}, Foraging ${xp(profile.skills.foraging.xp)}, Fishing ${xp(profile.skills.fishing.xp)}, Enchanting ${xp(profile.skills.enchanting.xp)}, Alchemy ${xp(profile.skills.alchemy.xp)}, Taming ${xp(profile.skills.taming.xp)}, Carpentry ${xp(profile.skills.carpentry.xp)}, Runecrafting ${xp(profile.skills.runecrafting.xp)}, Social ${xp(profile.skills.social.xp)}.`
      : "Skills: player has the Skills API disabled.",
  );

  lines.push(
    profile.slayers
      ? `Slayer XP -- Revenant ${xp(profile.slayers.zombie.xp)}, Tarantula ${xp(profile.slayers.spider.xp)}, Sven ${xp(profile.slayers.wolf.xp)}, Voidgloom ${xp(profile.slayers.enderman.xp)}, Inferno ${xp(profile.slayers.blaze.xp)}, Riftstalker ${xp(profile.slayers.vampire.xp)}.`
      : "Slayers: no slayer data for this profile.",
  );

  if (profile.dungeons) {
    const c = profile.dungeons.classes_xp;
    lines.push(
      `Dungeons -- Catacombs ${xp(profile.dungeons.catacombs_xp)} XP; classes: Healer ${xp(c.healer)}, Mage ${xp(c.mage)}, Berserk ${xp(c.berserk)}, Archer ${xp(c.archer)}, Tank ${xp(c.tank)}${profile.dungeons.selected_class ? `; playing as ${profile.dungeons.selected_class}` : ""}.`,
    );
  } else {
    lines.push("Dungeons: no dungeon data for this profile.");
  }

  if (profile.collections) {
    const top = Object.entries(profile.collections.amounts)
      .map(([id, amount]) => ({ id, amount: amount ?? 0 }))
      .sort((a, b) => b.amount - a.amount)
      .slice(0, 10);
    lines.push(
      top.length > 0
        ? `Top collections: ${top.map((e) => `${e.id}=${e.amount}`).join(", ")}.`
        : "Collections: no collection data for this profile.",
    );
  } else {
    lines.push("Collections: player has the Collections API disabled.");
  }

  if (profile.hotm) {
    const nodes = Object.entries(profile.hotm.nodes).sort((a, b) => b[1] - a[1]);
    lines.push(
      `Heart of the Mountain -- experience ${xp(profile.hotm.experience)}, tokens available ${profile.hotm.tokens_available ?? "unknown"}, mithril powder ${profile.hotm.powder_mithril ?? "unknown"}, gemstone powder ${profile.hotm.powder_gemstone ?? "unknown"}, glacite powder ${profile.hotm.powder_glacite ?? "unknown"}${nodes.length > 0 ? `; node levels: ${nodes.map(([id, lvl]) => `${id}=${lvl}`).join(", ")}` : ""}.`,
    );
  } else {
    lines.push("Heart of the Mountain: no mining data for this profile.");
  }

  return lines.join("\n");
}
