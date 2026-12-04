import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { LilFinderMascot } from "./LilFinderMascot";

afterEach(cleanup);
it("renders a self-contained mascot with an accessible thinking state", () => {
  const { rerender } = render(<LilFinderMascot />);
  expect(screen.getByRole("img", { name: "Lil Finder" }).tagName).toBe("svg");
  rerender(<LilFinderMascot thinking />);
  expect(screen.getByRole("img", { name: "Lil Finder thinking" })).toBeTruthy();
});
