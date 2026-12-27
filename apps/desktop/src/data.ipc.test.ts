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
