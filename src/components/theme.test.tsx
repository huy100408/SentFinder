import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeToggleButton } from "./Header";
import { applyTheme, loadTheme, saveTheme } from "../lib/theme";
import { useState } from "react";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function Wrap() {
  const [t, setT] = useState(loadTheme());
  return <ThemeToggleButton theme={t} setTheme={setT} />;
}

describe("theme persistence", () => {
  it("toggles and persists midnight", () => {
    saveTheme("sky");
    render(<Wrap />);
    fireEvent.click(screen.getByTestId("theme-toggle"));
    expect(localStorage.getItem("sf.theme")).toBe("midnight");
    expect(document.documentElement.getAttribute("data-theme")).toBe("midnight");
  });

  it("labels the switcher Sky Cloud / Midnight Finder and toggles back", async () => {
    saveTheme("sky");
    render(<Wrap />);
    expect(screen.getByText("Sky Cloud")).toBeTruthy();
    fireEvent.click(screen.getByTestId("theme-toggle"));
    expect(await screen.findByText("Midnight Finder")).toBeTruthy();
    fireEvent.click(screen.getByTestId("theme-toggle"));
    expect(localStorage.getItem("sf.theme")).toBe("sky");
    expect(document.documentElement.getAttribute("data-theme")).toBe("sky");
  });

  it("defaults to sky for unknown stored values", () => {
    localStorage.setItem("sf.theme", "olive");
    expect(loadTheme()).toBe("sky");
    applyTheme("sky");
    expect(document.documentElement.getAttribute("data-theme")).toBe("sky");
  });
});
