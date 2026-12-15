import type { components } from './schema';

export type CreateUrlRequest = components['schemas']['CreateUrlRequest'];
export type CreateUrlResponse = components['schemas']['CreateUrlResponse'];
export type UrlStatsResponse = components['schemas']['UrlStatsResponse'];
export type ErrorResponse = components['schemas']['ErrorResponse'];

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

export async function createShortUrl(
  payload: CreateUrlRequest,
  fetchImpl: typeof fetch = fetch,
): Promise<CreateUrlResponse> {
  const response = await fetchImpl('/urls', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as CreateUrlResponse;
}

export async function getShortUrlStats(
  code: string,
  fetchImpl: typeof fetch = fetch,
): Promise<UrlStatsResponse> {
  const trimmed = code.trim();
  const response = await fetchImpl(`/urls/${encodeURIComponent(trimmed)}/stats`, {
    method: 'GET',
    headers: { Accept: 'application/json' },
  });

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as UrlStatsResponse;
}
