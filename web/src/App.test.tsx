import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from './App';

function jsonRes(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('App mint, telemetry, and auth flows', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
  });

  it('keeps Short Link tab strictly free of QR controls', async () => {
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url === '/auth/me' || url === '/auth/refresh') {
        return jsonRes(401, { error: 'authentication required' });
      }
      if (url === '/urls' && method === 'POST') {
        return jsonRes(201, { short_url: 'http://localhost:80/demo-ui' });
      }
      if (url === '/urls/demo-ui/stats') {
        return jsonRes(200, {
          short_code: 'demo-ui',
          total_clicks: 5,
          last_clicked_at: '2026-12-15T12:00:00.000Z',
        });
      }
      return jsonRes(404, { error: 'not found' });
    });

    render(<App />);

    fireEvent.change(screen.getByLabelText(/Destination URL/i), {
      target: { value: 'https://example.com/ui-test' },
    });
    fireEvent.change(screen.getByLabelText(/Custom Alias/i), {
      target: { value: 'demo-ui' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Shorten URL/i }));

    expect(await screen.findByText('http://localhost:80/demo-ui')).toBeInTheDocument();
    expect(screen.getByText('https://example.com/ui-test')).toBeInTheDocument();
    expect(screen.getByLabelText(/Destination URL/i)).toHaveValue('');
    expect(
      screen.getByRole('button', { name: 'Copy http://localhost:80/demo-ui' }),
    ).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: /Download PNG/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /QR/i })).not.toBeInTheDocument();
  });

  it('prompts guest to sign in on QR tab, and lets signed-in users generate styled QR codes', async () => {
    const user = {
      id: '11111111-1111-1111-1111-111111111111',
      email: 'qr-user@example.com',
      created_at: '2026-12-16T00:00:00Z',
    };

    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url === '/auth/me') {
        return jsonRes(200, user);
      }
      if (url.startsWith('/urls?limit=20') && method === 'GET') {
        return jsonRes(200, { items: [], next_cursor: null });
      }
      if (url === '/urls' && method === 'POST') {
        return jsonRes(201, { short_url: 'http://localhost:80/qr-only' });
      }
      if (url === '/urls/qr-only/stats') {
        return jsonRes(200, {
          short_code: 'qr-only',
          total_clicks: 0,
          last_clicked_at: null,
        });
      }
      return jsonRes(404, { error: 'not found' });
    });

    render(<App />);
    expect(await screen.findByRole('button', { name: 'qr-user@example.com' })).toBeInTheDocument();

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

    fireEvent.change(screen.getByLabelText(/Enter your URL destination/i), {
      target: { value: 'https://example.com/qr-page-2' },
    });
    expect(screen.getByRole('button', { name: /Generate QR Code/i })).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Generate more/i }));
    expect(screen.getByLabelText(/Enter your URL destination/i)).toHaveValue('');
    expect(screen.getByRole('img', { name: /Standard QR Code preview/i })).toBeInTheDocument();
  });

  it('opens Sign In modal when guest tries to generate QR, and lets signed-in users shorten link + QR via split dropdown', async () => {
    const user = {
      id: '11111111-1111-1111-1111-111111111111',
      email: 'combo@example.com',
      created_at: '2026-12-16T00:00:00Z',
    };

    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url === '/auth/me' || url === '/auth/refresh') {
        return jsonRes(401, { error: 'authentication required' });
      }
      if (url === '/auth/login' && method === 'POST') {
        return jsonRes(200, user);
      }
      if (url.startsWith('/urls?limit=20') && method === 'GET') {
        return jsonRes(200, { items: [], next_cursor: null });
      }
      if (url === '/urls' && method === 'POST') {
        return jsonRes(201, { short_url: 'http://localhost:80/combo1' });
      }
      if (url === '/urls/combo1/stats') {
        return jsonRes(200, {
          short_code: 'combo1',
          total_clicks: 0,
          last_clicked_at: null,
        });
      }
      return jsonRes(404, { error: 'not found' });
    });

    render(<App />);

    // Guest sees no split dropdown on Short Link tab.
    expect(screen.queryByRole('button', { name: /More shorten options/i })).not.toBeInTheDocument();

    // Guest clicking QR CTA opens Sign In modal.
    fireEvent.click(screen.getByRole('tab', { name: /QR Code/i }));
    fireEvent.click(screen.getByRole('button', { name: /Sign in to Generate QR/i }));
    expect(screen.getByRole('dialog')).toBeInTheDocument();

    // Sign in via modal.
    fireEvent.change(screen.getByLabelText(/^Email$/i), {
      target: { value: 'combo@example.com' },
    });
    fireEvent.change(screen.getByLabelText(/^Password$/i), {
      target: { value: 'super-secret-pass' },
    });
    const submitButtons = screen.getAllByRole('button', { name: /^Sign In$/i });
    fireEvent.click(submitButtons[submitButtons.length - 1]);
    expect(await screen.findByRole('button', { name: 'combo@example.com' })).toBeInTheDocument();

    // Switch back to Short Link tab and choose "Shorten URL & QR Code" from split dropdown.
    fireEvent.click(screen.getByRole('tab', { name: /Short Link/i }));
    fireEvent.click(screen.getByRole('button', { name: /More shorten options/i }));
    fireEvent.click(screen.getByRole('menuitemradio', { name: /Shorten URL & QR Code/i }));

    fireEvent.change(screen.getByLabelText(/Destination URL/i), {
      target: { value: 'https://example.com/combo' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Shorten & QR/i }));

    expect(await screen.findByText('http://localhost:80/combo1')).toBeInTheDocument();
    expect(screen.getByAltText('QR code for http://localhost:80/combo1')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /Download PNG/i })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /Download SVG/i })).toBeInTheDocument();
  });

  it('highlights the invalid input field in red when backend rejects expires_at', async () => {
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url === '/auth/me' || url === '/auth/refresh') {
        return jsonRes(401, { error: 'authentication required' });
      }
      if (url === '/urls' && method === 'POST') {
        return jsonRes(400, { error: 'expires_at must be in the future' });
      }
      return jsonRes(404, { error: 'not found' });
    });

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

  it('opens Profile via header email with sidebar for Click Insights, API Keys, and Change Password', async () => {
    const user = {
      id: '11111111-1111-1111-1111-111111111111',
      email: 'alice@example.com',
      created_at: '2026-12-16T00:00:00Z',
    };

    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url === '/auth/me' || url === '/auth/refresh') {
        return jsonRes(401, { error: 'authentication required' });
      }
      if (url === '/auth/login' && method === 'POST') {
        return jsonRes(200, user);
      }
      if (url === '/auth/change-password' && method === 'POST') {
        return new Response(null, { status: 204 });
      }
      if (url.startsWith('/urls?limit=20') && method === 'GET') {
        return jsonRes(200, {
          items: [
            {
              short_code: 'my-link-1',
              short_url: 'http://localhost:80/my-link-1',
              long_url: 'https://example.com/owned',
              created_at: '2026-12-16T00:00:00Z',
              expires_at: null,
            },
          ],
          next_cursor: null,
        });
      }
      if (url === '/urls/my-link-1' && method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      if (url === '/api-keys' && method === 'GET') {
        return jsonRes(200, { items: [] });
      }
      if (url === '/api-keys' && method === 'POST') {
        return jsonRes(201, {
          id: '22222222-2222-2222-2222-222222222222',
          name: 'Postman',
          key_prefix: 'rg_demo12345',
          api_key: 'rg_demo12345_secret_plaintext',
          created_at: '2026-12-16T00:00:00Z',
        });
      }
      return jsonRes(404, { error: 'not found' });
    });

    render(<App />);

    // Open Sign In modal and sign in.
    fireEvent.click(screen.getByRole('button', { name: /^Sign In$/i }));
    fireEvent.change(screen.getByLabelText(/^Email$/i), {
      target: { value: 'alice@example.com' },
    });
    fireEvent.change(screen.getByLabelText(/^Password$/i), {
      target: { value: 'super-secret-pass' },
    });
    const submitButtons = screen.getAllByRole('button', { name: /^Sign In$/i });
    fireEvent.click(submitButtons[submitButtons.length - 1]);

    // Click user email in header to enter Profile view.
    const emailButton = await screen.findByRole('button', { name: 'alice@example.com' });
    fireEvent.click(emailButton);

    // Click Insights & My Links appear inside Profile.
    expect(await screen.findByText('/my-link-1')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /Delete my-link-1/i }));
    await waitFor(() => {
      expect(screen.queryByText('/my-link-1')).not.toBeInTheDocument();
    });

    // Switch sidebar to Personal API Keys and create a key.
    fireEvent.click(screen.getByRole('button', { name: /Personal API Keys/i }));
    fireEvent.change(screen.getByLabelText(/API key name/i), {
      target: { value: 'Postman' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Create Key/i }));
    expect(await screen.findByText('rg_demo12345_secret_plaintext')).toBeInTheDocument();

    // Switch sidebar to Change Password and update password.
    fireEvent.click(screen.getByRole('button', { name: /Change Password/i }));
    fireEvent.change(screen.getByLabelText(/^Current Password$/i), {
      target: { value: 'super-secret-pass' },
    });
    fireEvent.change(screen.getByLabelText(/^New Password/i), {
      target: { value: 'brand-new-secret-pass' },
    });
    fireEvent.change(screen.getByLabelText(/^Confirm New Password$/i), {
      target: { value: 'brand-new-secret-pass' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Update Password/i }));
    expect(await screen.findByText('Password updated successfully.')).toBeInTheDocument();
  });

  it('validates matching confirm password during registration and hides Online badge', async () => {
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = String(input);
      if (url === '/auth/me' || url === '/auth/refresh') {
        return jsonRes(401, { error: 'authentication required' });
      }
      return jsonRes(404, { error: 'not found' });
    });

    render(<App />);
    expect(screen.queryByText('Online')).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /^Sign In$/i }));
    fireEvent.click(screen.getByRole('tab', { name: /Create Account/i }));

    fireEvent.change(screen.getByLabelText(/^Email$/i), {
      target: { value: 'bob@example.com' },
    });
    fireEvent.change(screen.getByLabelText(/^Password/i), {
      target: { value: 'password123' },
    });
    const confirmInput = screen.getByLabelText(/Confirm Password/i);
    fireEvent.change(confirmInput, {
      target: { value: 'different123' },
    });

    // Show/hide password toggle skips Tab navigation and switches input type.
    const toggles = screen.getAllByRole('button', { name: /Show password/i });
    expect(toggles).toHaveLength(2);
    expect(toggles[0]).toHaveAttribute('tabindex', '-1');
    expect(screen.getByLabelText(/^Password/i)).toHaveAttribute('type', 'password');
    fireEvent.click(toggles[0]);
    expect(screen.getByLabelText(/^Password/i)).toHaveAttribute('type', 'text');

    const submitButtons = screen.getAllByRole('button', { name: /Create Account/i });
    fireEvent.click(submitButtons[submitButtons.length - 1]);

    expect(await screen.findByText('Passwords do not match.')).toBeInTheDocument();
    expect(confirmInput).toHaveAttribute('aria-invalid', 'true');
    expect(confirmInput).toHaveClass('input--error');
  });
});
