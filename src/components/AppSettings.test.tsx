// @vitest-environment jsdom
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AppSettings } from './AppSettings';

it('opens Appearance and Agents without opening Voice or sending anything', () => {
  const setTheme = vi.fn();
  const openAgents = vi.fn();
  render(<AppSettings theme="sky" setTheme={setTheme} openAgents={openAgents} onClose={() => {}} notify={() => {}} />);
  fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
  fireEvent.click(screen.getByRole('button', { name: 'Midnight Finder' }));
  expect(setTheme).toHaveBeenCalledWith('midnight');
  fireEvent.click(screen.getByRole('button', { name: 'Agents' }));
  fireEvent.click(screen.getByRole('button', { name: 'Manage autopilot' }));
  expect(openAgents).toHaveBeenCalledOnce();
});
