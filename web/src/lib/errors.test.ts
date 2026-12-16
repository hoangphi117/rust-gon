import { describe, expect, it } from 'vitest';
import { ApiClientError } from '../api/client';
import { getErrorField, toUserErrorMessage } from './errors';

describe('toUserErrorMessage', () => {
  it('maps backend expires_at error to user-friendly message', () => {
    const err = new ApiClientError(400, 'expires_at must be in the future');
    expect(toUserErrorMessage(err)).toBe('Expiration date and time must be in the future.');
  });

  it('maps SSRF and URL validation errors without system jargon', () => {
    expect(
      toUserErrorMessage(
        new ApiClientError(400, 'internal or loopback host is not allowed (SSRF protection)'),
      ),
    ).toBe('Private or local network URLs cannot be shortened.');

    expect(
      toUserErrorMessage(
        new ApiClientError(400, 'unsupported URL scheme: only http and https are allowed'),
      ),
    ).toBe('Only http:// and https:// links are supported.');
  });

  it('maps alias conflict, reserved alias, rate limit, and 404 errors', () => {
    expect(toUserErrorMessage(new ApiClientError(409, 'alias already exists'))).toBe(
      'That custom alias is already taken. Please choose another.',
    );
    expect(
      toUserErrorMessage(new ApiClientError(400, 'alias conflicts with a reserved system path')),
    ).toBe('That custom alias is unavailable. Please choose another.');
    expect(toUserErrorMessage(new ApiClientError(429, 'rate limit exceeded', 10))).toBe(
      'Too many requests. Please wait a moment before trying again.',
    );
    expect(toUserErrorMessage(new ApiClientError(404, 'short link not found or expired'))).toBe(
      'This short link was not found or has expired.',
    );
  });

  it('falls back cleanly for unknown or non-API errors', () => {
    expect(toUserErrorMessage(new ApiClientError(500, 'internal server error'))).toBe(
      'Something went wrong on our side. Please try again.',
    );
    expect(toUserErrorMessage(new Error('network'))).toBe(
      'Unable to connect. Please check your connection and try again.',
    );
  });

  it('identifies the corresponding form field for validation errors', () => {
    expect(getErrorField(new ApiClientError(400, 'expires_at must be in the future'))).toBe(
      'expiresAt',
    );
    expect(getErrorField(new ApiClientError(409, 'alias already exists'))).toBe('alias');
    expect(getErrorField(new ApiClientError(400, 'invalid URL format'))).toBe('longUrl');
    expect(getErrorField(new ApiClientError(429, 'rate limit exceeded', 5))).toBeNull();
  });

  it('maps auth and API key errors cleanly', () => {
    expect(toUserErrorMessage(new ApiClientError(409, 'email already registered'))).toBe(
      'An account with this email already exists.',
    );
    expect(toUserErrorMessage(new ApiClientError(401, 'invalid email or password'))).toBe(
      'Incorrect email or password.',
    );
    expect(toUserErrorMessage(new ApiClientError(404, 'api key not found'))).toBe(
      'This API key was already revoked or does not exist.',
    );
  });
});
