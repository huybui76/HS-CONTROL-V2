import { fireEvent, render, screen } from '@testing-library/svelte';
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
    expect(screen.getByText('HIỆN TẠI')).toBeTruthy();
    expect(screen.getByText('NEXT')).toBeTruthy();
    expect(screen.getByText('CÒN LẠI')).toBeTruthy();
  });

  it('offers every transport control with an accessible name', () => {
    render(App);
    for (const name of ['Về đầu (Enter)', 'Phát (Space)', 'Dừng và về đầu', 'Hoàn tác']) {
      expect(screen.getByLabelText(name)).toBeTruthy();
    }
  });

  it('does not crash without a core and shows the empty project state', () => {
    render(App);
    expect(screen.getByPlaceholderText('Chưa đặt tên')).toBeTruthy();
    expect(screen.getByText('Chưa có folder nào.')).toBeTruthy();
  });

  it('the language menu changes the labels', async () => {
    render(App);
    await fireEvent.click(screen.getByRole('button', { name: 'Ngôn ngữ' }));
    await fireEvent.click(screen.getByRole('menuitem', { name: /English/ }));
    expect(await screen.findByText('CURRENT')).toBeTruthy();
  });

  it('the right panel switches tabs', async () => {
    render(App);
    const osc = screen.getByRole('tab', { name: /OSC/ });
    const other = screen.getByRole('tab', { name: /OTHER|KHÁC/ });
    expect(osc.getAttribute('aria-selected')).toBe('true');
    await fireEvent.click(other);
    expect(other.getAttribute('aria-selected')).toBe('true');
    expect(osc.getAttribute('aria-selected')).toBe('false');
  });
});
