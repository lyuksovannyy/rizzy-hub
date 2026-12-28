import { expect, test } from 'vite-plus/test';

import { inShort } from './cause';

test('a short reason is its first sentence, and a dot in an address ends none', () => {
    expect(inShort('Its address nas.example.test does not resolve. Check it on the server’s page.')).toBe(
        'Its address nas.example.test does not resolve.',
    );
});

test('a long one loses its middle, never the cause at its end', () => {
    expect(
        inShort(
            'Caddy says: loading new config: http app module: start: listening on :443: listen tcp :443: bind: address already in use',
        ),
    ).toBe('Caddy says: loading new … listen tcp :443: bind: address already in use');
    expect(
        inShort(
            "The proxy has not applied the sign-in yet: Its address oracle-arm-1.example.test does not resolve. Check the address on the server's page.",
        ),
    ).toBe('The proxy has not applied … oracle-arm-1.example.test does not resolve.');
});

test('one endless word is cut too', () => {
    const short = inShort(`${'a'.repeat(100)}${'b'.repeat(100)}`);
    expect(short).toMatch(/^a+ … b+$/);
    expect(short).toHaveLength(72);
});
