import { afterEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  vi.mocked(invoke).mockReset();
});

test("account IPC preserves empty unclassified names and uses camelCase arguments", async () => {
  vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
  vi.mocked(invoke).mockResolvedValue(18);
  const { deleteAccount, renameAccount } = await import("./data");

  await expect(deleteAccount("")).resolves.toBe(18);
  expect(invoke).toHaveBeenLastCalledWith("delete_account", {
    accountName: "",
  });
  await expect(renameAccount("", "MisakaMikoto008")).resolves.toBe(18);
  expect(invoke).toHaveBeenLastCalledWith("rename_account", {
    oldName: "",
    newName: "MisakaMikoto008",
  });
});

test("match edits and snapshots use the Tauri IPC contract", async () => {
  vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
  const details = {
    map_name: "风暴点",
    legend: "恶灵",
    placement: 2,
    kills: 6,
    assists: 3,
    knocks: 7,
    damage: 1800,
    rank_tier: "Platinum I",
    rank_points: 11450,
    rp_delta: 128,
    account_name: "MisakaMikoto008",
  };
  vi.mocked(invoke).mockResolvedValueOnce(true);
  const { getMatchSnapshot, updateMatchDetails } = await import("./data");
  await expect(updateMatchDetails("match", details)).resolves.toBe(true);
  expect(invoke).toHaveBeenLastCalledWith("update_match_details", {
    matchId: "match",
    details,
  });

  for (const rank of [
    { rank_tier: "", rank_points: null },
    { rank_tier: "Platinum I", rank_points: 10450 },
  ]) {
    await updateMatchDetails("match", { ...details, ...rank, kills: 4 });
    expect(invoke).toHaveBeenLastCalledWith("update_match_details", {
      matchId: "match",
      details: {
        ...details,
        ...rank,
        kills: 4,
        rank_tier: rank.rank_tier || null,
      },
    });
  }
  vi.mocked(invoke).mockResolvedValueOnce("data:image/jpeg;base64,/9j/");
  await expect(getMatchSnapshot("match")).resolves.toBe(
    "data:image/jpeg;base64,/9j/",
  );
  expect(invoke).toHaveBeenLastCalledWith("get_match_snapshot", {
    matchId: "match",
  });
});

test("match deletion IPC keeps the optional video flag explicit", async () => {
  vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
  vi.mocked(invoke).mockResolvedValue(true);
  const { deleteMatch } = await import("./data");
  await expect(deleteMatch("match", false)).resolves.toBe(true);
  expect(invoke).toHaveBeenLastCalledWith("delete_match", {
    matchId: "match",
    deleteVideoFile: false,
  });
});
