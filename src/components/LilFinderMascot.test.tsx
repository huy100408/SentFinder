import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LilFinderMascot } from "./LilFinderMascot";

afterEach(cleanup);

describe("LilFinder SVG fallback", () => {
  it("renders inline SVG when the png errors", () => {
    render(<LilFinderMascot />);
    const img = screen.getByAltText("Lil Finder");
    fireEvent.error(img);
    expect(screen.getByTestId("lil-finder-fallback")).toBeTruthy();
  });
});
