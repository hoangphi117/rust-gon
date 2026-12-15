export interface LedgerEntry {
  shortCode: string;
  shortUrl: string;
  longUrl: string;
  createdAt: string;
  expiresAt: string | null;
}

const STORAGE_KEY = 'rust-gon.ledger.v1';
const MAX_ENTRIES = 25;

export function loadLedger(): LedgerEntry[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return [];
    }
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as LedgerEntry[]) : [];
  } catch {
    return [];
  }
}

function persistLedger(entries: LedgerEntry[]): LedgerEntry[] {
  const capped = entries.slice(0, MAX_ENTRIES);
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(capped));
  } catch {
    // Ignore storage quota failures in restricted browsing contexts.
  }
  return capped;
}

export function saveLedgerEntry(entry: LedgerEntry): LedgerEntry[] {
  const current = loadLedger().filter((item) => item.shortCode !== entry.shortCode);
  return persistLedger([entry, ...current]);
}

export function removeLedgerEntry(shortCode: string): LedgerEntry[] {
  const next = loadLedger().filter((item) => item.shortCode !== shortCode);
  return persistLedger(next);
}

export function clearLedger(): LedgerEntry[] {
  return persistLedger([]);
}
