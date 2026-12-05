import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { Companion } from "./Companion";
import { loadTheme } from "../lib/theme";

afterEach(() => {
  cleanup();
  localStorage.removeItem("sf.theme");
  document.documentElement.removeAttribute("data-theme");
});

test("switches and remembers the phone theme using the desktop theme names", () => {
  render(<Companion />);
  const button = screen.getByRole("button", { name: "Theme" });
  expect(document.documentElement.dataset.theme).toBe("sky");
  fireEvent.click(button);
  expect(document.documentElement.dataset.theme).toBe("midnight");
  expect(loadTheme()).toBe("midnight");
  fireEvent.click(button);
  expect(document.documentElement.dataset.theme).toBe("sky");
  expect(loadTheme()).toBe("sky");
});
