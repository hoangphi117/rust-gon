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
  const response = await fetchImpl(`/urls/${encodeURIComponent(trimmed)}/stats`, {
    method: 'GET',
    headers: { Accept: 'application/json' },
  });

  if (!response.ok) {
    throw await parseError(response);
  }

  return (await response.json()) as UrlStatsResponse;
}
