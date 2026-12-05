import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ComponentProps } from "react";
import { DeviceDrop } from "./DeviceDrop";
import * as drop from "../lib/drop";

vi.mock("../lib/drop", () => ({
  getDropSettings: vi.fn(), setDropSettings: vi.fn(), sendClipboard: vi.fn(), planDrop: vi.fn(), sendFiles: vi.fn(),
  listenDropProgress: vi.fn(async () => () => {}), listenClipboardPicker: vi.fn(async () => () => {}),
  listenClipboardReceived: vi.fn(async () => () => {}),
  listenNativeDrop: vi.fn(async () => () => {}),
  chooseDropPaths: vi.fn(),
  formatDropSize: (n: number) => `${n} B`,
}));

const own = "1".repeat(64);
const peer = "2".repeat(64);
const impostor = "3".repeat(64);
const initial = { inbox_dir: "inbox", accept_clipboard: false, accept_files: false, accept_from: null };
const file = { path: "C:/test/sample.txt", name: "sample.txt", is_dir: false, size: 32, files: 1, error: null };

function show() {
  const props: ComponentProps<typeof DeviceDrop> = {
    workspaceId: "scratch", localDeviceId: own,
    devices: [{ id: own, name: "This PC" }, { id: peer, name: "Peer" }, { id: impostor, name: "Peer" }],
    agents: ["agent-a", "agent-b"], notify: vi.fn(),
  };
  render(<DeviceDrop {...props} />);
  return props;
}

async function open(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
  return screen.findByRole("dialog", { name });
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(drop.getDropSettings).mockResolvedValue(initial);
  vi.mocked(drop.setDropSettings).mockImplementation(async (_id, settings) => settings);
  vi.mocked(drop.sendClipboard).mockResolvedValue(undefined);
  vi.mocked(drop.chooseDropPaths).mockResolvedValue([file.path]);
  vi.mocked(drop.planDrop).mockResolvedValue({ items: [file], total_bytes: 32, warn: null, refuse: null });
});
afterEach(cleanup);

describe("desktop device handoffs", () => {
  it("does not opt in or trust workspace membership; accepts only a manually verified key", async () => {
    show();
    const dialog = await open("Device handoff settings");
    const clipboard = await within(dialog).findByRole("checkbox", { name: /replace this device’s clipboard/ });
    const files = within(dialog).getByRole("checkbox", { name: /copy trusted drops/ });
    expect((clipboard as HTMLInputElement).checked).toBe(false);
    expect((files as HTMLInputElement).checked).toBe(false);
    const key = within(dialog).getByLabelText("Independently verified device key");
    fireEvent.change(key, { target: { value: "Peer" } });
    expect((within(dialog).getByRole("button", { name: "Add verified key" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(key, { target: { value: peer } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add verified key" }));
    expect(drop.setDropSettings).not.toHaveBeenCalled();
    fireEvent.click(clipboard);
    fireEvent.click(within(dialog).getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(drop.setDropSettings).toHaveBeenCalledWith("scratch", { ...initial, accept_from: [peer], accept_clipboard: true }));
  });

  it("opens from the shortcut without reading/sending the clipboard, then sends only to an explicitly verified key", async () => {
    vi.mocked(drop.getDropSettings).mockResolvedValue({ ...initial, accept_from: [peer, own] });
    show();
    await waitFor(() => expect(drop.listenClipboardPicker).toHaveBeenCalled());
    act(() => vi.mocked(drop.listenClipboardPicker).mock.calls[0][0]());
    const dialog = await screen.findByRole("dialog", { name: "Send clipboard to device" });
    const picker = await within(dialog).findByRole("combobox", { name: "Verified destination" });
    expect(Array.from((picker as HTMLSelectElement).options).map((o) => o.value)).toEqual(["", peer]);
    expect(drop.sendClipboard).not.toHaveBeenCalled();
    fireEvent.change(picker, { target: { value: peer } });
    expect(within(dialog).getByText(peer)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Send clipboard" }));
    await waitFor(() => expect(drop.sendClipboard).toHaveBeenCalledWith("scratch", peer));
  });

  it("requires explicit confirmation for big drops and correlates local preparation progress", async () => {
    vi.mocked(drop.planDrop).mockResolvedValue({ items: [file], total_bytes: 700_000_000, warn: "Large drop", refuse: null });
    let finish!: (value: Awaited<ReturnType<typeof drop.sendFiles>>) => void;
    vi.mocked(drop.sendFiles).mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    const props = show();
    const dialog = await open("Send files to agent");
    fireEvent.click(within(dialog).getByRole("button", { name: "Choose files" }));
    await within(dialog).findByText("Large drop");
    fireEvent.change(within(dialog).getByLabelText("Recipient agent"), { target: { value: "agent-a" } });
    const button = within(dialog).getByRole("button", { name: "Send files" }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(within(dialog).getByRole("checkbox", { name: /confirm this large drop/ }));
    fireEvent.click(button);
    await waitFor(() => expect(drop.sendFiles).toHaveBeenCalledTimes(1));
    const [, agent, paths, confirmed, request_id] = vi.mocked(drop.sendFiles).mock.calls[0];
    expect([agent, paths, confirmed]).toEqual(["agent-a", [file.path], true]);
    const progress = { name: file.name, phase: "preparing", done: 12, total: 32 };
    act(() => vi.mocked(drop.listenDropProgress).mock.calls[0][0]({ workspace_id: "scratch", request_id: "unrelated", progress }));
    expect(within(dialog).queryByText(/12 B of 32 B/)).toBeNull();
    act(() => vi.mocked(drop.listenDropProgress).mock.calls[0][0]({ workspace_id: "scratch", request_id, progress }));
    expect(within(dialog).getByText(/12 B of 32 B/)).toBeTruthy();
    await act(async () => finish({} as Awaited<ReturnType<typeof drop.sendFiles>>));
    expect(props.notify).toHaveBeenCalledWith(expect.stringMatching(/queued/i));
  });

  it("routes physical native file drops to sidebar agents or a feed with a blank recipient", async () => {
    show();
    await waitFor(() => expect(drop.listenNativeDrop).toHaveBeenCalled());
    act(() => vi.mocked(drop.listenNativeDrop).mock.calls[0][0]({ paths: [file.path], agent: "agent-b" }));
    let dialog = await screen.findByRole("dialog", { name: "Send files to agent" });
    expect((within(dialog).getByLabelText("Recipient agent") as HTMLSelectElement).value).toBe("agent-b");
    await waitFor(() => expect(drop.planDrop).toHaveBeenCalledWith([file.path]));
    act(() => vi.mocked(drop.listenNativeDrop).mock.calls[0][0]({ paths: [file.path] }));
    dialog = await screen.findByRole("dialog", { name: "Send files to agent" });
    expect((within(dialog).getByLabelText("Recipient agent") as HTMLSelectElement).value).toBe("");
  });

  it("does not send a refused drop even with an assigned recipient", async () => {
    vi.mocked(drop.planDrop).mockResolvedValue({ items: [file], total_bytes: 5_000_000_000, warn: null, refuse: "Too large" });
    show();
    const dialog = await open("Send files to agent");
    fireEvent.click(within(dialog).getByRole("button", { name: "Choose files" }));
    await within(dialog).findByText("Too large");
    fireEvent.change(within(dialog).getByLabelText("Recipient agent"), { target: { value: "agent-a" } });
    const button = within(dialog).getByRole("button", { name: "Send files" }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(button);
    expect(drop.sendFiles).not.toHaveBeenCalled();
  });
});
