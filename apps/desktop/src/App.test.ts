import { render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';

describe('App', () => {
  it('renders the idle timecode and dev version outside Tauri', async () => {
    render(App);
    expect(screen.getByTestId('timecode').textContent).toBe('00:00:00:00');
    expect(await screen.findByText('dev')).toBeTruthy();
  });
});
