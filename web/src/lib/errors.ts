import { ApiClientError } from '../api/client';

const EXACT_ERROR_MAP: Record<string, string> = {
  'expires_at must be in the future': 'Expiration date and time must be in the future.',
  'URL must not be empty': 'Please enter a destination URL.',
  'invalid URL format': 'Please enter a valid URL (for example, https://example.com).',
  'unsupported URL scheme: only http and https are allowed':
    'Only http:// and https:// links are supported.',
  'URL is missing a host': 'Please enter a complete URL with a domain name.',
  'internal or loopback host is not allowed (SSRF protection)':
    'Private or local network URLs cannot be shortened.',
  "alias may only contain ASCII letters, digits, '-' and '_'":
    'Custom alias can only use letters, numbers, hyphens (-), and underscores (_).',
  'alias conflicts with a reserved system path':
    'That custom alias is unavailable. Please choose another.',
  'alias already exists': 'That custom alias is already taken. Please choose another.',
  'short link not found or expired': 'This short link was not found or has expired.',
  'short link not found': 'This short link was not found.',
  'invalid email address': 'Please enter a valid email address.',
  'password must be between 8 and 128 characters': 'Password must be between 8 and 128 characters.',
  'email already registered': 'An account with this email already exists.',
  'invalid email or password': 'Incorrect email or password.',
  'current password is incorrect': 'Current password is incorrect.',
  'new password must be different from current password':
    'New password must be different from your current password.',
  'authentication required': 'Please sign in to continue.',
  'API key name must be between 1 and 64 characters':
    'Please enter a key name between 1 and 64 characters.',
  'api key not found': 'This API key was already revoked or does not exist.',
  'rate limit exceeded': 'Too many requests. Please wait a moment before trying again.',
  'internal server error': 'Something went wrong on our side. Please try again.',
};

export type FormField = 'longUrl' | 'alias' | 'expiresAt';

export function getErrorField(error: unknown): FormField | null {
  if (!(error instanceof ApiClientError)) {
    return null;
  }

  const msg = error.message;
  if (
    msg === 'URL must not be empty' ||
    msg === 'invalid URL format' ||
    msg === 'URL is missing a host' ||
    msg.startsWith('unsupported URL scheme') ||
    msg.startsWith('internal or loopback host') ||
    msg.startsWith('URL exceeds maximum length')
  ) {
    return 'longUrl';
  }

  if (
    msg === 'alias already exists' ||
    msg === 'alias conflicts with a reserved system path' ||
    msg.startsWith('alias may only contain') ||
    msg.startsWith('alias length must be between') ||
    error.status === 409
  ) {
    return 'alias';
  }

  if (msg === 'expires_at must be in the future') {
    return 'expiresAt';
  }

  return null;
}

export function toUserErrorMessage(error: unknown): string {
  if (!(error instanceof ApiClientError)) {
    return 'Unable to connect. Please check your connection and try again.';
  }

  const mapped = EXACT_ERROR_MAP[error.message];
  if (mapped) {
    return mapped;
  }

  if (error.message.startsWith('URL exceeds maximum length')) {
    return 'That URL is too long. Please use a shorter link.';
  }
  if (error.message.startsWith('alias length must be between')) {
    return 'Custom alias must be between 3 and 64 characters.';
  }

  if (error.status === 429) {
    return 'Too many requests. Please wait a moment before trying again.';
  }
  if (error.status === 404) {
    return 'This short link was not found or has expired.';
  }
  if (error.status === 409) {
    return 'That custom alias is already taken. Please choose another.';
  }
  if (error.status >= 500) {
    return 'Something went wrong on our side. Please try again.';
  }

  return 'Please check your input and try again.';
}
