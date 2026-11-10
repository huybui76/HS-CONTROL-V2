import { render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';

describe('App', () => {
  it('renders the idle timecode and dev version outside Tauri', async () => {
    render(App);
    expect(screen.getByTestId('timecode').textContent).toBe('00:00:00:00');
    // Outside Tauri there is no core to ask, so the footer says `vdev`.
    expect(await screen.findByText('vdev')).toBeTruthy();
  });

  it('shows the Vietnamese labels by default', () => {
    render(App);
    expect(screen.getByText('Hiện tại')).toBeTruthy();
    expect(screen.getByText('Cue tiếp theo')).toBeTruthy();
  });

  it('offers every transport control with an accessible name', () => {
    render(App);
    for (const name of [
      'Về đầu (Enter)',
      'Phát (Space)',
      'Dừng và về đầu',
      'Tới cue kế (T)',
    ]) {
      expect(screen.getByLabelText(name)).toBeTruthy();
    }
  });

  it('does not crash without a core and shows the empty project state', () => {
    render(App);
    expect(screen.getByText('Chưa đặt tên')).toBeTruthy();
    expect(screen.getByText('Chưa có folder nào.')).toBeTruthy();
  });

  it('the language switch changes the labels', async () => {
    render(App);
    const select = screen.getByLabelText('Ngôn ngữ') as HTMLSelectElement;
    select.value = 'en';
    select.dispatchEvent(new Event('change', { bubbles: true }));
    expect(await screen.findByText('Current')).toBeTruthy();
  });
});
