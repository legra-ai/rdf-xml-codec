#!/usr/bin/env python3
"""Write XML literals with the exclusive canonical text that libxml2 gives them.

    scripts/xml_literal_cases.py [COUNT [SEED]] > tests/xml_literals/exclusive.tsv

The named cases come first, then COUNT generated ones. Each line has a name, the
attributes of an element around the literal, the literal and its canonical text.
Needs `xmllint` of libxml2.

libxml2 writes `&` in a namespace name without a reference, which is not XML, and
refuses a relative name. `tests/xml_literals.rs` has such names. Python's own
`canonicalize` is no judge: it chooses other prefixes and changes comments.
"""

import random
import re
import subprocess
import sys

AROUND = 'xmlns:u="urn:u:" xmlns="urn:d:"'
NAMED = [
    ("empty", AROUND, ""),
    ("text only", AROUND, "a &amp; b"),
    ("no namespace", "", "<b/>"),
    ("an unused namespace is left out", AROUND, '<b xmlns="" xmlns:v="urn:v:"></b>'),
    ("a used one is declared", AROUND, "<u:b/>"),
    ("the default namespace is declared", AROUND, "<b/>"),
    ("on each outer element", AROUND, "<b/>\n<u:b/><b/>"),
    ("not again inside", AROUND, "<b><b/><u:b><u:b/></u:b><u:b/></b>"),
    ("not again if declared again", AROUND, '<u:b><u:b xmlns:u="urn:u:"><u:b/></u:b></u:b>'),
    ("another namespace", AROUND, '<u:b><u:b xmlns:u="urn:v:"><u:b/></u:b><u:b/></u:b>'),
    ("and back", AROUND, '<u:b><u:b xmlns:u="urn:v:"><u:b xmlns:u="urn:u:"/></u:b></u:b>'),
    ("used by an attribute", AROUND, '<b u:a="1"/>'),
    ("first used deep inside", AROUND, "<b><c><u:d/><u:d/></c></b>"),
    ("undeclared at first", AROUND, '<b xmlns=""><c/></b>'),
    ("undeclared inside", AROUND, '<b><c xmlns=""><d/><u:d/></c><c/></b>'),
    ("undeclared and declared again", AROUND, '<b><c xmlns=""><d xmlns="urn:d:"/></c></b>'),
    ("undeclared under a prefix", AROUND, '<u:b xmlns=""><c/></u:b>'),
    ("undeclared under an unwritten default", AROUND, '<u:b><c xmlns=""><d/></c></u:b>'),
    (
        "attributes by namespace and name",
        'xmlns:a="urn:z:" xmlns:z="urn:a:"',
        '<b a:a="1" z:b="2" b="3" z:a="4" a="5" B="6" xml:lang="en"/>',
    ),
    (
        "namespaces by prefix",
        'xmlns="urn:0:" xmlns:z="urn:1:" xmlns:a="urn:2:" xmlns:B="urn:3:"',
        '<b z:x="" a:x="" B:x=""/>',
    ),
    ("language around it", 'xml:lang="fr" xmlns="urn:d:"', "<b/>"),
    ("language inside", 'xml:lang="fr"', '<b xml:lang="en"><c xml:lang="en"/></b>'),
    ("base around it", 'xml:base="http://b.org/"', '<b href="x"/>'),
    ("base inside", 'xml:base="http://b.org/"', '<b xml:base="y/" xml:space="preserve"/>'),
    ("comments", AROUND, "<!-- a --><b><!--b--></b><!-- <c>& -->"),
    ("processing instructions", AROUND, "<?a  b?><b><?c?></b><?d e ?>"),
    ("character data sections", AROUND, "<b><![CDATA[<&>\"]]>x<![CDATA[]]]]><![CDATA[>]]></b>"),
    ("references", AROUND, '<b a="&#9;&#10;&#13;&lt;&gt;&quot;&#39;&#xe9;">&#9;&#10;&#13;&lt;&gt;&quot;</b>'),
    ("spaces in tags", AROUND, "<b\n  a = '1'\tc='\n2'  ></b\n><b  />"),
    ("the prefix of a used declaration in text", AROUND, '<b a="u:x">u:y</b>'),
    ("the xml prefix declared", "", '<b xmlns:xml="http://www.w3.org/XML/1998/namespace" xml:lang="en"/>'),
]

SPACE = "http://www.w3.org/XML/1998/namespace"
URIS = ["urn:1:", "urn:2:", "http://e.org/", "http://e.org/a#"]
TEXTS = ["x", " ", "\n", "&amp;", "&lt;", ">", '"', "&#13;", "&#x41;", "é", "\U0001f600", "<![CDATA[<b>&]]>"]
VALUES = ["x", " ", "\n", "\t", "&amp;", "&lt;", ">", "&quot;", "&#39;", "&#13;", "&#10;", "&#9;", "é"]


class Generator:
    """Random content that is well-formed with the prefixes in scope."""

    def __init__(self, seed):
        self.random = random.Random(seed)

    def text(self, parts):
        return "".join(self.random.choices(parts, k=self.random.randrange(4)))

    def declarations(self, scope, chance):
        """New declarations, and the scope with them."""
        scope, written = dict(scope), []
        for prefix in self.random.sample(["", "a", "b", "c", "B"], 5):
            if self.random.random() < chance:
                uri = self.random.choice(URIS + [""] if prefix == "" else URIS)
                scope[prefix] = uri
                name = f"xmlns:{prefix}" if prefix else "xmlns"
                written.append(f'{name}="{uri}"')
        return scope, written

    def element(self, scope, depth):
        scope, attributes = self.declarations(scope, 0.12)
        names = set()
        prefixes = [prefix for prefix in scope if prefix] + ["", "", "xml"]
        for _ in range(self.random.choice([0, 0, 1, 2, 3, 5])):
            prefix, local = self.random.choice(prefixes), self.random.choice(["a", "b", "x.y", "A", "é"])
            name = (scope.get(prefix) if prefix else None, local)
            if prefix == "xml":
                name = (SPACE, "lang")
                local = "lang"
            if name not in names:
                names.add(name)
                written = f"{prefix}:{local}" if prefix else local
                value = "en" if prefix == "xml" else self.text(VALUES)
                attributes.append(f'{written}="{value}"')
        self.random.shuffle(attributes)
        prefix = self.random.choice(list(scope) + [""])
        name = (f"{prefix}:" if prefix else "") + self.random.choice(["e", "f", "g-1"])
        gap = self.random.choice([" ", "\n ", "  "])
        start = f"<{name}" + "".join(gap + attribute for attribute in attributes)
        content = self.content(scope, depth + 1)
        return f"{start}/>" if not content else f"{start}>{content}</{name}>"

    def content(self, scope, depth):
        parts = []
        for _ in range(self.random.randrange(4 if depth else 5)):
            kind = self.random.random()
            if kind < 0.55 and depth < 5:
                parts.append(self.element(scope, depth))
            elif kind < 0.62:
                parts.append("<!-- c & <d> -->")
            elif kind < 0.68:
                parts.append("<?p  d e?>")
            else:
                parts.append(self.text(TEXTS))
        return "".join(parts)

    def case(self, number):
        scope, around = self.declarations({"": ""}, 0.6)
        return f"generated {number}", " ".join(around), self.content(scope, 0)


def document(cases):
    items = "".join(
        f"<zz:w {around}><zz:i>{content}</zz:i></zz:w>" for _, around, content in cases
    )
    return f'<zz:r xmlns:zz="urn:zz">{items}</zz:r>'


def literals(text, cases):
    found = re.findall(r"<zz:i>(.*?)</zz:i>", text, re.DOTALL)
    if len(found) != len(cases):
        raise SystemExit(f"{len(found)} literals of {len(cases)}")
    return found


def escape(text):
    for plain, escaped in [("\\", "\\\\"), ("\n", "\\n"), ("\t", "\\t"), ("\r", "\\r")]:
        text = text.replace(plain, escaped)
    return text


def main():
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 300
    generator = Generator(int(sys.argv[2]) if len(sys.argv) > 2 else 1)
    cases = NAMED + [generator.case(number) for number in range(count)]
    source = document(cases)
    run = subprocess.run(
        ["xmllint", "--exc-c14n", "-"], input=source.encode(), capture_output=True, check=True
    )
    expected = literals(run.stdout.decode(), cases)
    for (name, around, content), text in zip(cases, expected):
        print("\t".join(escape(field) for field in (name, around, content, text)))


if __name__ == "__main__":
    main()
