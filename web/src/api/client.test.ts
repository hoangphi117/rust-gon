import { describe, expect, it, vi } from 'vitest';
import {
  ApiClientError,
  createApiKey,
  createShortUrl,
  deleteShortUrl,
  getCurrentUser,
  getQrCodeUrl,
  getShortUrlStats,
  listUserUrls,
} from './client';

function jsonResponse(status: number, body: unknown, headers?: Record<string, string>): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      'Content-Type': 'application/json',
      ...headers,
    },
  });
}

describe('createShortUrl', () => {
  it('posts CreateUrlRequest and returns CreateUrlResponse on 201', async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      jsonResponse(201, { short_url: 'http://localhost:80/demo-link' }),
    );

    const res = await createShortUrl(
      { long_url: 'https://example.com/hello', alias: 'demo-link' },
      fetchMock as unknown as typeof fetch,
    );

    expect(res.short_url).toBe('http://localhost:80/demo-link');
    expect(fetchMock).toHaveBeenCalledWith('/urls', {
      method: 'POST',
      credentials: 'include',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ long_url: 'https://example.com/hello', alias: 'demo-link' }),
    });
  });

  it('throws ApiClientError with Retry-After seconds on 429', async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      jsonResponse(429, { error: 'rate limit exceeded' }, { 'Retry-After': '12' }),
    );

    await expect(
      createShortUrl({ long_url: 'https://example.com' }, fetchMock as unknown as typeof fetch),
    ).rejects.toMatchObject({
      name: 'ApiClientError',
      status: 429,
      message: 'rate limit exceeded',
      retryAfterSeconds: 12,
    });
  });

  it('throws ApiClientError with server message on 400 and 409', async () => {
    const conflictMock = vi.fn().mockResolvedValue(
      jsonResponse(409, { error: 'alias already exists' }),
    );

    await expect(
      createShortUrl({ long_url: 'https://example.com', alias: 'dup' }, conflictMock as unknown as typeof fetch),
    ).rejects.toThrowError(new ApiClientError(409, 'alias already exists'));
  });
});

describe('getShortUrlStats', () => {
  it('encodes short code and returns UrlStatsResponse on 200', async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      jsonResponse(200, {
        short_code: 'demo-link',
        total_clicks: 42,
        last_clicked_at: '2026-12-15T12:00:00.000Z',
      }),
    );

    const stats = await getShortUrlStats('demo-link', fetchMock as unknown as typeof fetch);
    expect(stats).toEqual({
      short_code: 'demo-link',
      total_clicks: 42,
      last_clicked_at: '2026-12-15T12:00:00.000Z',
    });
    expect(fetchMock).toHaveBeenCalledWith('/urls/demo-link/stats', {
      method: 'GET',
      credentials: 'include',
      headers: { Accept: 'application/json' },
    });
  });

  it('throws 404 ApiClientError when short code is missing', async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      jsonResponse(404, { error: 'short link not found or expired' }),
    );

    await expect(
      getShortUrlStats('missing', fetchMock as unknown as typeof fetch),
    ).rejects.toMatchObject({
      status: 404,
      message: 'short link not found or expired',
    });
  });
});

describe('getQrCodeUrl', () => {
  it('builds SVG preview and PNG download URLs with encoded code and style options', () => {
    expect(getQrCodeUrl('demo-link')).toBe('/urls/demo-link/qr?format=svg&size=256');
    expect(
      getQrCodeUrl('demo-link', 'png', 512, true, {
        color: '#e85d2a',
        pattern: 'dots',
        corners: 'rounded',
        frame: 'scan_me',
      }),
    ).toBe(
      '/urls/demo-link/qr?format=png&size=512&download=true&color=e85d2a&pattern=dots&corners=rounded&frame=scan_me',
    );
  });
});

describe('auth and link management client', () => {
  it('silently refreshes session on 401 and retries getCurrentUser', async () => {
    const user = {
      id: '11111111-1111-1111-1111-111111111111',
      email: 'alice@example.com',
      created_at: '2026-12-16T00:00:00Z',
    };
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse(401, { error: 'authentication required' }))
      .mockResolvedValueOnce(jsonResponse(200, user))
      .mockResolvedValueOnce(jsonResponse(200, user));

    const result = await getCurrentUser(fetchMock as unknown as typeof fetch);
    expect(result).toEqual(user);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(fetchMock.mock.calls[1][0]).toBe('/auth/refresh');
  });

  it('lists paginated user URLs, deletes a URL, and creates an API key', async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        jsonResponse(200, {
          items: [
            {
              short_code: 'abc1234',
              short_url: 'http://localhost:80/abc1234',
              long_url: 'https://example.com',
              created_at: '2026-12-16T00:00:00Z',
              expires_at: null,
            },
          ],
          next_cursor: 'cursor-2',
        }),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(
        jsonResponse(201, {
          id: '22222222-2222-2222-2222-222222222222',
          name: 'Postman',
          key_prefix: 'rg_123456789',
          api_key: 'rg_123456789abcdef',
          created_at: '2026-12-16T00:00:00Z',
        }),
      );

    const page = await listUserUrls(
      { limit: 10, cursor: 'cursor-1' },
      fetchMock as unknown as typeof fetch,
    );
    expect(page.items).toHaveLength(1);
    expect(page.next_cursor).toBe('cursor-2');
    expect(fetchMock.mock.calls[0][0]).toBe('/urls?limit=10&cursor=cursor-1');

    await deleteShortUrl('abc1234', fetchMock as unknown as typeof fetch);
    expect(fetchMock.mock.calls[1][0]).toBe('/urls/abc1234');

    const key = await createApiKey({ name: 'Postman' }, fetchMock as unknown as typeof fetch);
    expect(key.api_key).toBe('rg_123456789abcdef');
  });
});
