import type { components } from './schema';

export type CreateUrlRequest = components['schemas']['CreateUrlRequest'];
export type CreateUrlResponse = components['schemas']['CreateUrlResponse'];
export type UrlStatsResponse = components['schemas']['UrlStatsResponse'];
export type ErrorResponse = components['schemas']['ErrorResponse'];
export type AuthCredentialsRequest = components['schemas']['AuthCredentialsRequest'];
export type ChangePasswordRequest = components['schemas']['ChangePasswordRequest'];
export type UserResponse = components['schemas']['UserResponse'];
export type CreateApiKeyRequest = components['schemas']['CreateApiKeyRequest'];
export type ApiKeySummary = components['schemas']['ApiKeySummary'];
export type CreateApiKeyResponse = components['schemas']['CreateApiKeyResponse'];
export type ListApiKeysResponse = components['schemas']['ListApiKeysResponse'];
export type UrlItem = components['schemas']['UrlItem'];
export type ListUrlsResponse = components['schemas']['ListUrlsResponse'];

export class ApiClientError extends Error {
  readonly status: number;
  readonly retryAfterSeconds: number | null;

  constructor(status: number, message: string, retryAfterSeconds: number | null = null) {
    super(message);
    this.name = 'ApiClientError';
    this.status = status;
    this.retryAfterSeconds = retryAfterSeconds;
  }
}

async function parseError(response: Response): Promise<ApiClientError> {
  const retryHeader = response.headers.get('Retry-After');
  const parsedRetry = retryHeader ? Number.parseInt(retryHeader, 10) : Number.NaN;
  const retryAfterSeconds = Number.isFinite(parsedRetry) && parsedRetry > 0 ? parsedRetry : null;

  try {
    const data = (await response.json()) as Partial<ErrorResponse>;
    const msg =
      typeof data.error === 'string' && data.error.trim().length > 0
        ? data.error
        : `Request failed with HTTP ${response.status}`;
    return new ApiClientError(response.status, msg, retryAfterSeconds);
  } catch {
    return new ApiClientError(
      response.status,
      `Request failed with HTTP ${response.status}`,
      retryAfterSeconds,
    );
  }
}

async function fetchWithAutoRefresh(
  input: string,
  init: RequestInit,
  fetchImpl: typeof fetch = fetch,
): Promise<Response> {
  const requestInit: RequestInit = {
    ...init,
    credentials: 'include',
  };

  const firstResponse = await fetchImpl(input, requestInit);
  if (firstResponse.status !== 401) {
    return firstResponse;
  }

  const refreshResponse = await fetchImpl('/auth/refresh', {
    method: 'POST',
    credentials: 'include',
  });
  if (!refreshResponse.ok) {
    return firstResponse;
  }

  return fetchImpl(input, requestInit);
}

export async function createShortUrl(
  payload: CreateUrlRequest,
  fetchImpl: typeof fetch = fetch,
): Promise<CreateUrlResponse> {
  const response = await fetchImpl('/urls', {
    method: 'POST',
    credentials: 'include',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as CreateUrlResponse;
}

export type QrFormat = 'svg' | 'png';
export type QrPattern = 'square' | 'rounded' | 'dots';
export type QrCorners = 'square' | 'rounded';
export type QrFrame = 'none' | 'border' | 'scan_me';

export interface QrStyleOptions {
  color?: string;
  pattern?: QrPattern;
  corners?: QrCorners;
  frame?: QrFrame;
}

export function getQrCodeUrl(
  code: string,
  format: QrFormat = 'svg',
  size = 256,
  download = false,
  style?: QrStyleOptions,
): string {
  const params = new URLSearchParams({
    format,
    size: String(size),
  });
  if (download) {
    params.set('download', 'true');
  }
  if (style?.color) {
    params.set('color', style.color.replace(/^#/, ''));
  }
  if (style?.pattern && style.pattern !== 'square') {
    params.set('pattern', style.pattern);
  }
  if (style?.corners && style.corners !== 'square') {
    params.set('corners', style.corners);
  }
  if (style?.frame && style.frame !== 'none') {
    params.set('frame', style.frame);
  }
  return `/urls/${encodeURIComponent(code.trim())}/qr?${params.toString()}`;
}

export async function getShortUrlStats(
  code: string,
  fetchImpl: typeof fetch = fetch,
): Promise<UrlStatsResponse> {
  const trimmed = code.trim();
  const response = await fetchWithAutoRefresh(
    `/urls/${encodeURIComponent(trimmed)}/stats`,
    {
      method: 'GET',
      headers: { Accept: 'application/json' },
    },
    fetchImpl,
  );

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as UrlStatsResponse;
}

export async function registerUser(
  payload: AuthCredentialsRequest,
  fetchImpl: typeof fetch = fetch,
): Promise<UserResponse> {
  const response = await fetchImpl('/auth/register', {
    method: 'POST',
    credentials: 'include',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as UserResponse;
}

export async function loginUser(
  payload: AuthCredentialsRequest,
  fetchImpl: typeof fetch = fetch,
): Promise<UserResponse> {
  const response = await fetchImpl('/auth/login', {
    method: 'POST',
    credentials: 'include',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as UserResponse;
}

export async function logoutUser(fetchImpl: typeof fetch = fetch): Promise<void> {
  await fetchImpl('/auth/logout', {
    method: 'POST',
    credentials: 'include',
  });
}

export async function changePassword(
  payload: ChangePasswordRequest,
  fetchImpl: typeof fetch = fetch,
): Promise<void> {
  const response = await fetchWithAutoRefresh(
    '/auth/change-password',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    },
    fetchImpl,
  );

  if (!response.ok) {
    throw await parseError(response);
  }
}

export async function getCurrentUser(
  fetchImpl: typeof fetch = fetch,
): Promise<UserResponse | null> {
  const response = await fetchWithAutoRefresh(
    '/auth/me',
    {
      method: 'GET',
      headers: { Accept: 'application/json' },
    },
    fetchImpl,
  );

  if (response.status === 401) {
    return null;
  }
  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as UserResponse;
}

export async function listApiKeys(
  fetchImpl: typeof fetch = fetch,
): Promise<ListApiKeysResponse> {
  const response = await fetchWithAutoRefresh(
    '/api-keys',
    {
      method: 'GET',
      headers: { Accept: 'application/json' },
    },
    fetchImpl,
  );

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as ListApiKeysResponse;
}

export async function createApiKey(
  payload: CreateApiKeyRequest,
  fetchImpl: typeof fetch = fetch,
): Promise<CreateApiKeyResponse> {
  const response = await fetchWithAutoRefresh(
    '/api-keys',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    },
    fetchImpl,
  );

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as CreateApiKeyResponse;
}

export async function revokeApiKey(
  id: string,
  fetchImpl: typeof fetch = fetch,
): Promise<void> {
  const response = await fetchWithAutoRefresh(
    `/api-keys/${encodeURIComponent(id)}`,
    {
      method: 'DELETE',
    },
    fetchImpl,
  );

  if (!response.ok) {
    throw await parseError(response);
  }
}

export async function listUserUrls(
  params: { limit?: number; cursor?: string | null } = {},
  fetchImpl: typeof fetch = fetch,
): Promise<ListUrlsResponse> {
  const search = new URLSearchParams();
  if (params.limit !== undefined) {
    search.set('limit', String(params.limit));
  }
  if (params.cursor) {
    search.set('cursor', params.cursor);
  }
  const qs = search.toString();
  const url = qs.length > 0 ? `/urls?${qs}` : '/urls';

  const response = await fetchWithAutoRefresh(
    url,
    {
      method: 'GET',
      headers: { Accept: 'application/json' },
    },
    fetchImpl,
  );

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as ListUrlsResponse;
}

export async function deleteShortUrl(
  code: string,
  fetchImpl: typeof fetch = fetch,
): Promise<void> {
  const response = await fetchWithAutoRefresh(
    `/urls/${encodeURIComponent(code.trim())}`,
    {
      method: 'DELETE',
    },
    fetchImpl,
  );

  if (!response.ok) {
    throw await parseError(response);
  }
}
