import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from './App';

describe('App mint and telemetry flow', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
  });

  it('keeps Short Link tab strictly free of QR controls and updates stats', async () => {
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
    fireEvent.click(screen.getByRole('button', { name: /Shorten URL/i }));

    expect(await screen.findByText('http://localhost:80/demo-ui')).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: /Download PNG/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /QR/i })).not.toBeInTheDocument();

    await waitFor(() => {
      expect(screen.getByText('5')).toBeInTheDocument();
    });
    expect(screen.getByText('/demo-ui')).toBeInTheDocument();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
  });

  it('shows live QR preview, applies style/color options, and keeps QR tab free of Short Link controls', async () => {
    vi.spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ short_url: 'http://localhost:80/qr-only' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        }),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            short_code: 'qr-only',
            total_clicks: 0,
            last_clicked_at: null,
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          },
        ),
      );

    render(<App />);

    fireEvent.click(screen.getByRole('tab', { name: /QR Code/i }));
    expect(screen.getByRole('img', { name: /Standard QR Code preview/i })).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Dots pattern/i }));
    fireEvent.click(screen.getByRole('button', { name: /Rounded corners/i }));
    fireEvent.click(screen.getByRole('button', { name: /Color Rust Orange/i }));
    fireEvent.click(screen.getByRole('button', { name: /^Scan Me frame$/i }));

    fireEvent.change(screen.getByLabelText(/Enter your URL destination/i), {
      target: { value: 'https://example.com/qr-page' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Generate QR Code/i }));

    expect(
      await screen.findByAltText('QR code for https://example.com/qr-page'),
    ).toHaveAttribute(
      'src',
      '/urls/qr-only/qr?format=svg&size=256&color=e85d2a&pattern=dots&corners=rounded&frame=scan_me',
    );
    expect(screen.getByRole('link', { name: /Download PNG/i })).toHaveAttribute(
      'href',
      '/urls/qr-only/qr?format=png&size=512&download=true&color=e85d2a&pattern=dots&corners=rounded&frame=scan_me',
    );
    expect(screen.getByRole('link', { name: /Download SVG/i })).toHaveAttribute(
      'href',
      '/urls/qr-only/qr?format=svg&size=512&download=true&color=e85d2a&pattern=dots&corners=rounded&frame=scan_me',
    );
    expect(screen.queryByRole('button', { name: /Copy Short URL/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('link', { name: /Open Link/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Generate QR Code/i })).not.toBeInTheDocument();

    // Editing URL brings back Generate QR Code button.
    fireEvent.change(screen.getByLabelText(/Enter your URL destination/i), {
      target: { value: 'https://example.com/qr-page-2' },
    });
    expect(screen.getByRole('button', { name: /Generate QR Code/i })).toBeInTheDocument();

    // Clicking Generate more resets form and preview.
    fireEvent.click(screen.getByRole('button', { name: /Generate more/i }));
    expect(screen.getByLabelText(/Enter your URL destination/i)).toHaveValue('');
    expect(screen.getByRole('img', { name: /Standard QR Code preview/i })).toBeInTheDocument();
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
    fireEvent.click(screen.getByRole('button', { name: /Shorten URL/i }));

    expect(
      await screen.findByText('Expiration date and time must be in the future.'),
    ).toBeInTheDocument();
    expect(expiresInput).toHaveAttribute('aria-invalid', 'true');
    expect(expiresInput).toHaveClass('input--error');
  });
});
