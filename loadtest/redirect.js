import http from 'k6/http';
import { check } from 'k6';

export const options = {
  vus: 10,
  duration: '10s',
};

const BASE_URL = __ENV.BASE_URL || 'http://nginx:80';

export default function () {
  const res = http.get(`${BASE_URL}/nonexistent-code`, { redirects: 0 });
  check(res, {
    'status is 302 or 404': (r) => r.status === 302 || r.status === 404,
  });
}
