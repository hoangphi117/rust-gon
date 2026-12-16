import { beforeEach, describe, expect, it } from 'vitest';
import { extractShortCode, toUtcRfc3339 } from './format';
import { clearLedger, loadLedger, removeLedgerEntry, saveLedgerEntry } from './ledger';

describe('format helpers', () => {
  it('extracts short code from full short_url or raw code', () => {
    expect(extractShortCode('http://localhost:80/0000001')).toBe('0000001');
    expect(extractShortCode('https://short.example.com/demo-link/')).toBe('demo-link');
    expect(extractShortCode('  custom_1  ')).toBe('custom_1');
  });

  it('converts local datetime input to RFC 3339 UTC string or null', () => {
    expect(toUtcRfc3339('')).toBeNull();
    const iso = toUtcRfc3339('2027-01-01T12:30');
    expect(iso).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/);
  });
});

describe('ledger storage', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('saves, deduplicates by shortCode, and keeps newest first', () => {
    saveLedgerEntry({
      shortCode: 'aaa1111',
      shortUrl: 'http://localhost/aaa1111',
      longUrl: 'https://example.com/1',
      createdAt: '2026-12-15T10:00:00.000Z',
      expiresAt: null,
    });
    saveLedgerEntry({
      shortCode: 'bbb2222',
      shortUrl: 'http://localhost/bbb2222',
      longUrl: 'https://example.com/2',
      createdAt: '2026-12-15T10:01:00.000Z',
      expiresAt: null,
    });
    const updated = saveLedgerEntry({
      shortCode: 'aaa1111',
      shortUrl: 'http://localhost/aaa1111',
      longUrl: 'https://example.com/1-updated',
      createdAt: '2026-12-15T10:02:00.000Z',
      expiresAt: null,
    });

    expect(updated).toHaveLength(2);
    expect(updated[0].shortCode).toBe('aaa1111');
    expect(updated[1].shortCode).toBe('bbb2222');
    expect(loadLedger()).toHaveLength(2);
  });

  it('removes a single entry or clears all entries', () => {
    saveLedgerEntry({
      shortCode: 'x1',
      shortUrl: 'http://localhost/x1',
      longUrl: 'https://example.com/x1',
      createdAt: '2026-12-15T10:00:00.000Z',
      expiresAt: null,
    });
    expect(removeLedgerEntry('x1')).toEqual([]);
    saveLedgerEntry({
      shortCode: 'x2',
      shortUrl: 'http://localhost/x2',
      longUrl: 'https://example.com/x2',
      createdAt: '2026-12-15T10:00:00.000Z',
      expiresAt: null,
    });
    expect(clearLedger()).toEqual([]);
  });
});
