import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from './App';

describe('App mint and telemetry flow', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
  });

  it('mints a short link, updates the ledger, and loads click stats', async () => {
    const fetchSpy = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ short_url: 'http://localhost:80/demo-ui' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        }),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            short_code: 'demo-ui',
            total_clicks: 5,
            last_clicked_at: '2026-12-15T12:00:00.000Z',
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          },
        ),
      );

    render(<App />);

    fireEvent.change(screen.getByLabelText(/Destination URL/i), {
      target: { value: 'https://example.com/ui-test' },
    });
    fireEvent.change(screen.getByLabelText(/Custom Alias/i), {
      target: { value: 'demo-ui' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Shorten Link/i }));

    expect(await screen.findByText('http://localhost:80/demo-ui')).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByText('5')).toBeInTheDocument();
    });
    expect(screen.getByText('/demo-ui')).toBeInTheDocument();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
  });

  it('highlights the invalid input field in red when backend rejects expires_at', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(
      new Response(JSON.stringify({ error: 'expires_at must be in the future' }), {
        status: 400,
        headers: { 'Content-Type': 'application/json' },
      }),
    );

    render(<App />);

    fireEvent.change(screen.getByLabelText(/Destination URL/i), {
      target: { value: 'https://example.com/past' },
    });
    const expiresInput = screen.getByLabelText(/Expires At/i);
    fireEvent.change(expiresInput, { target: { value: '2020-01-01T00:00' } });
    fireEvent.click(screen.getByRole('button', { name: /Shorten Link/i }));

    expect(
      await screen.findByText('Expiration date and time must be in the future.'),
    ).toBeInTheDocument();
    expect(expiresInput).toHaveAttribute('aria-invalid', 'true');
    expect(expiresInput).toHaveClass('input--error');
  });
});
