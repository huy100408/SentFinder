import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { Companion } from "./Companion";
import { PRIVACY_URL, SUPPORT_EMAIL } from "./About";

afterEach(cleanup);

test("About shows the privacy policy and developer contact inside the app, and closes", async () => {
  render(<Companion />);
  fireEvent.click(screen.getByRole("button", { name: "About" }));
  expect(screen.getByRole("heading", { name: "About SentFinder" })).toBeTruthy();
  expect(screen.getByText(/does not collect any data/)).toBeTruthy();
  expect(screen.getByText(PRIVACY_URL)).toBeTruthy();
  expect(screen.getByText(SUPPORT_EMAIL)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  // The sheet slides away, then unmounts.
  await waitFor(() => expect(screen.queryByRole("heading", { name: "About SentFinder" })).toBeNull());
});