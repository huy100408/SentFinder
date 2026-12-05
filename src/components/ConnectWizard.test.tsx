import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ConnectWizard } from "./ConnectWizard";
import * as g from "../lib/phoneGates";

vi.mock("../lib/phoneGates");
vi.mock("../lib/api", () => ({ joinQrSvg: vi.fn(async () => "") }));

beforeEach(() => {
  vi.mocked(g.discoverAgentClis).mockResolvedValue([
    { id: "hermes", found: true, version: "hermes 1.2", away_supported: false, reason: "Installed. No verified native pre-tool permission hook adapter." },
    { id: "codex", found: false, version: null, away_supported: false, reason: "Not found on PATH." },
  ]);
  vi.mocked(g.pairingPreview).mockResolvedValue({ ticket: "t", owner_device_id: "o", fingerprint: "f" });
  vi.mocked(g.awayStatus).mockResolvedValue({ enabled: false, phone_device_id: null, supported: false, reason: "No supported agent runner." });
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });

test("walks CLI discovery, pairing and an honest unavailable Away status", async () => {
  render(<ConnectWizard workspaceId="w1" devices={[]} />);
  expect(await screen.findByText(/found \(hermes 1.2\)/)).toBeTruthy();
  expect(screen.getByText(/codex/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  expect(await screen.findByRole("region", { name: "Pair phone" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  expect(await screen.findByText("unavailable")).toBeTruthy();
  expect(screen.getByText(/No supported agent runner/)).toBeTruthy();
  expect(screen.getByText(/not an OS sandbox/)).toBeTruthy();
});
