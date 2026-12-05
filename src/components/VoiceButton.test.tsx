// @vitest-environment jsdom
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { VoiceButton } from './VoiceButton';

afterEach(() => vi.restoreAllMocks());

it('does not send text to Fish until requested, and shows a playback error', async () => {
  const speak = vi.fn().mockRejectedValue(new Error('Configure a Fish Audio key in Voice settings.'));
  render(<VoiceButton text="Hello from Lil Finder" generate={speak} />);
  expect(speak).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Speak reply' }));
  await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('Configure'));
  expect(speak).toHaveBeenCalledWith('Hello from Lil Finder');
});
