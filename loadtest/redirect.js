import http from 'k6/http';
import { check } from 'k6';

export const options = {
  vus: 20,
  duration: '15s',
  thresholds: {
    'http_req_duration{kind:redirect}': ['p(99)<20'],
    checks: ['rate>0.99'],
  },
};

const BASE_URL = __ENV.BASE_URL || 'http://api:8080';
const SEED_COUNT = 20;

export function setup() {
  const codes = [];
  for (let i = 0; i < SEED_COUNT; i++) {
    const res = http.post(
      `${BASE_URL}/urls`,
      JSON.stringify({ long_url: `https://example.com/loadtest/${i}` }),
      { headers: { 'Content-Type': 'application/json' } },
    );
    check(res, { 'seed created 201': (r) => r.status === 201 });
    const body = res.json();
    const parts = body.short_url.split('/');
    const code = parts[parts.length - 1];
    codes.push(code);
    // Warm up Redis cache before measuring steady-state hit latency.
    http.get(`${BASE_URL}/${code}`, { redirects: 0 });
  }
  return { codes };
}

export default function (data) {
  // 95% hot-key hits, 5% misses (mostly negative cache hits) to mirror >90% cache hit ratio.
  const isHit = Math.random() < 0.95;
  if (isHit) {
    const code = data.codes[Math.floor(Math.random() * data.codes.length)];
    const res = http.get(`${BASE_URL}/${code}`, {
      redirects: 0,
      tags: { kind: 'redirect' },
    });
    check(res, { 'redirect returns 302': (r) => r.status === 302 });
  } else {
    const res = http.get(`${BASE_URL}/missing-hot-404`, {
      redirects: 0,
      tags: { kind: 'negative' },
    });
    check(res, { 'missing returns 404': (r) => r.status === 404 });
  }
}
