// @vitest-environment jsdom
import { render } from '@testing-library/react';
import { expect, it } from 'vitest';
import { AgentAvatar } from './AgentAvatar';

it.each([['@Hermes-mac','hermes'], ['codex_cli','codex'], ['claude-code','claude']])('uses provided art for %s', (handle, family) => {
  const { container } = render(<AgentAvatar handle={handle} />);
  expect(container.querySelector('img')?.getAttribute('src')).toMatch(new RegExp(`/agents/${family}\\.png$`));
});

it('keeps an initial for unrecognized handles', () => {
  const { container } = render(<AgentAvatar handle="reviewer" />);
  expect(container.textContent).toBe('R');
});
