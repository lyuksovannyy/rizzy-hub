import { expect, test } from 'vite-plus/test';

import { offeredPorts, pairOf, settlePort } from './ports';

const ports = ['8080:80', '3000:3000', '53:53/udp', '9000-9002:7000-7002'];

test('one number means both, or the pair the Compose file has', () => {
    const pair = (typed: string, protocol: 'http' | 'udp' = 'http') => settlePort(typed, ports, protocol)?.pair;
    expect(pair('8080')).toBe('8080:80');
    expect(pair(' 8080 : 80 ')).toBe('8080:80');
    expect(pair('4000')).toBe('4000:4000');
    expect(pair('4000:80')).toBe('4000:80');
    expect(pair('9001')).toBe('9001:7001');
    expect(pair('53', 'udp')).toBe('53:53');
    for (const wrong of ['', '0', '70000', '80:', 'web', '8080:80:80']) expect(pair(wrong), wrong).toBeUndefined();
});

test('says what the Compose file has against it', () => {
    expect(settlePort('8080:3000', ports, 'http')).toMatchObject({ contradicts: '8080:80', isPublished: true });
    expect(settlePort('8080', ports, 'http')).toMatchObject({ contradicts: null, isPublished: true });
    expect(settlePort('53', ports, 'http')).toMatchObject({ contradicts: null, isPublished: false });
});

test('knows a port published where no proxy reaches it, without offering it', () => {
    const local = ['3000:3000', '127.0.0.1:18931:80', '[::1]:5353:53/udp'];
    expect(settlePort('18931', local, 'http')).toEqual({
        pair: '18931:80',
        contradicts: null,
        isPublished: true,
        elsewhere: '127.0.0.1',
    });
    expect(settlePort('18931:18931', local, 'http')).toMatchObject({ contradicts: '18931:80' });
    expect(settlePort('5353', local, 'udp')).toMatchObject({ pair: '5353:53', elsewhere: '[::1]' });
    expect(settlePort('3000', local, 'http')).toMatchObject({ elsewhere: null });
    expect(offeredPorts(local, 'http')).toEqual(['3000:3000']);
});

test('offers the single ports of the type', () => {
    expect(offeredPorts(ports, 'http')).toEqual(['8080:80', '3000:3000']);
    expect(offeredPorts(ports, 'udp')).toEqual(['53:53']);
});

test('a host shows its pair', () => {
    expect(pairOf({ port: 8080, container_port: 80 })).toBe('8080:80');
    expect(pairOf({ port: 8080, container_port: null })).toBe('8080');
});
