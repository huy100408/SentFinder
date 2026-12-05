import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { PairPhone } from "./PairPhone";
import * as g from "../lib/phoneGates";
import { joinQrSvg } from "../lib/api";

vi.mock("../lib/phoneGates");
vi.mock("../lib/api", () => ({ joinQrSvg: vi.fn() }));
const devices = [{ id: "owner", name: "Desktop" }, { id: "ph", name: "iPhone" }];

beforeEach(() => {
  vi.mocked(joinQrSvg).mockResolvedValue("<svg/>");
  vi.mocked(g.pairingPreview).mockResolvedValue({ ticket: "sf2-ticket", owner_device_id: "owner", fingerprint: "oooooooo" });
  vi.mocked(g.pairingConfirmPhone).mockResolvedValue(true);
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });

test("shows ticket and fingerprint locally and excludes the owner from phone choices", async () => {
  render(<PairPhone workspaceId="w1" devices={devices} />);
  expect((await screen.findByTestId("ticket")).textContent).toBe("sf2-ticket");
  expect(screen.getByTestId("owner-fingerprint").textContent).toBe("oooooooo");
  expect(screen.queryByRole("option", { name: "Desktop" })).toBeNull();
});

test("trusts only after selecting a phone and typing a fingerprint", async () => {
  const onPaired = vi.fn();
  render(<PairPhone workspaceId="w1" devices={devices} onPaired={onPaired} />);
  await screen.findByTestId("ticket");
  const button = screen.getByRole("button", { name: "Trust this phone" }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "ph" } });
  expect(button.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText(/Fingerprint shown/), { target: { value: "abcd-1234" } });
  fireEvent.click(button);
  await screen.findByRole("status");
  expect(g.pairingConfirmPhone).toHaveBeenCalledWith("w1", "ph", "abcd-1234");
  expect(onPaired).toHaveBeenCalledWith("ph");
});

test("a rejected fingerprint is shown and nothing is marked paired", async () => {
  vi.mocked(g.pairingConfirmPhone).mockRejectedValue(new Error("fingerprint does not match"));
  render(<PairPhone workspaceId="w1" devices={devices} />);
  await screen.findByTestId("ticket");
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "ph" } });
  fireEvent.change(screen.getByLabelText(/Fingerprint shown/), { target: { value: "bad" } });
  fireEvent.click(screen.getByRole("button", { name: "Trust this phone" }));
  expect((await screen.findByRole("alert")).textContent).toMatch(/does not match/);
  await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
});

test("replacing a phone needs an explicit second confirmation and never calls the first-pair command", async () => {
  vi.mocked(g.pairingReplacePhone).mockResolvedValue(true);
  render(<PairPhone workspaceId="w1" devices={devices} />);
  await screen.findByTestId("ticket");
  fireEvent.click(screen.getByLabelText(/Replace the phone/));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "ph" } });
  fireEvent.change(screen.getByLabelText(/Fingerprint shown/), { target: { value: "abcd-1234" } });
  fireEvent.click(screen.getByRole("button", { name: "Replace phone…" }));
  expect(g.pairingReplacePhone).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Confirm replace" }));
  await screen.findByRole("status");
  expect(g.pairingReplacePhone).toHaveBeenCalledWith("w1", "ph", "abcd-1234");
  expect(g.pairingConfirmPhone).not.toHaveBeenCalled();
});

test("cancelling the replace confirmation does nothing", async () => {
  render(<PairPhone workspaceId="w1" devices={devices} />);
  await screen.findByTestId("ticket");
  fireEvent.click(screen.getByLabelText(/Replace the phone/));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "ph" } });
  fireEvent.change(screen.getByLabelText(/Fingerprint shown/), { target: { value: "abcd-1234" } });
  fireEvent.click(screen.getByRole("button", { name: "Replace phone…" }));
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(g.pairingReplacePhone).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Replace phone…" })).toBeTruthy();
});
