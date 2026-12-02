# lingojet-native

On-device translation for Node.js with [Lingojet](https://github.com/Soflutionltd/lingojet): models downloaded once, then translation with no network and no account. Loading and translating run off Node's event loop and return promises.

```js
const { Translator } = require('lingojet-native')

const translator = await Translator.download('en', 'fr')
console.log(await translator.translate('Thanks for your message. See you Thursday.'))
console.log(await translator.translateTexts(['Good morning.', 'Thank you.']))
console.log(await translator.translateHtml('<p>Read <a href="/about">our story</a>.</p>'))
```

For the browser, use [`lingojet`](../../packages/lingojet) (WebAssembly). Built with `npm run build` in `bindings/node`.
