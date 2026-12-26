import { expect, test } from 'vite-plus/test';

import { splitQuestion } from './confirm';

test('a question is told apart from what it costs', () => {
    expect(splitQuestion('Remove cloud.example.net? It stops answering at once.')).toEqual([
        'Remove cloud.example.net?',
        'It stops answering at once.',
    ]);
    expect(splitQuestion('Remove https://a.b/?x=1?')).toEqual(['Remove https://a.b/?x=1?', null]);
    expect(splitQuestion('This cannot be undone.')).toEqual(['Are you sure?', 'This cannot be undone.']);
});
