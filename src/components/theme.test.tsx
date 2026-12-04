import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeToggleButton } from "./Header";
import { loadTheme, saveTheme } from "../lib/theme";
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
});
