import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { LilFinderMascot } from "./LilFinderMascot";

afterEach(cleanup);

it("renders the 3D mascot image, not an SVG robot", () => {
  const { container } = render(<LilFinderMascot />);
  const img = screen.getByRole("img", { name: "Lil Finder" }) as HTMLImageElement;
  expect(img.tagName).toBe("IMG");
  expect(img.getAttribute("src")).toBe("/lil-finder.png");
  expect(container.querySelector("svg")).toBeNull();
});

it("honours size and mood props", () => {
  const { container, rerender } = render(<LilFinderMascot size={36} float={false} />);
  expect((container.firstElementChild as HTMLElement).style.width).toBe("36px");
  expect(container.firstElementChild?.getAttribute("data-mood")).toBe("idle");
  expect(screen.queryAllByTestId("lf-spark")).toHaveLength(0);
  rerender(<LilFinderMascot mood="working" />);
  expect(container.firstElementChild?.getAttribute("data-mood")).toBe("working");
  expect(screen.getAllByTestId("lf-spark").length).toBeGreaterThan(0);
  rerender(<LilFinderMascot mood="excited" />);
  expect(container.firstElementChild?.getAttribute("data-mood")).toBe("excited");
  expect(screen.queryAllByTestId("lf-spark")).toHaveLength(0);
});
