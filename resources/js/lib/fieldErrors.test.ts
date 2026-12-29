import { expect, test } from 'vite-plus/test';

import { inWords } from './fieldErrors';

test('a missing value is asked for by the name above the field', () => {
    const missing = 'The client id field is required.';
    expect(inWords(missing, 'Client ID', 'Type')).toBe('Type the client ID.');
    expect(inWords(missing, 'Address', 'Type', '192.168.1.20 or 203.0.113.9')).toBe(
        'Type the address, like 192.168.1.20.',
    );
    expect(inWords(missing, 'User', 'Type', 'the account that runs Podman')).toBe('Type the user.');
    expect(inWords(missing, 'SSH user, not root', 'Type', 'rizzy')).toBe('Type the SSH user, like rizzy.');
    expect(inWords(missing, 'Search URL ({query} is replaced)', 'Type')).toBe('Type the search URL.');
    expect(inWords(missing, 'DNS server', 'Choose')).toBe('Choose the DNS server.');
});

test('other rules keep their words, and the hub speaks for itself', () => {
    expect(inWords('The port field must be between 1 and 65535.', 'Port (optional)', 'Type')).toBe(
        'Port must be between 1 and 65535.',
    );
    expect(inWords('The public port field must be an integer.', 'Public port (optional)', 'Type')).toBe(
        'Type the public port as a whole number.',
    );
    expect(inWords('Another service has this name.', 'Name', 'Type')).toBe('Another service has this name.');
});
