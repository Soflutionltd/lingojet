# lingojet for Python

On-device translation with [Lingojet](https://github.com/Soflutionltd/lingojet): models downloaded once, then translation with no network and no account.

```python
from lingojet import Translator

translator = Translator.download("en", "fr")
print(translator.translate("Thanks for your message. See you Thursday."))
print(translator.translate_texts(["Good morning.", "Thank you."]))
print(translator.translate_html('<p>Read <a href="/about">our story</a>.</p>'))
```

Translation releases the GIL: several Python threads can translate at once. Built with `maturin build --release` in `bindings/python`.
