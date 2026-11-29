---
created: 2026-11-29
creator: Andyou <andyou@animagram.jp>
lang: ja
modified: 2026-11-29
title: Vocabularies for human-readable data schemas
translations: none
---

人間が同一性(identity)を認識し、それを静的に記述可能な全て(とその集合)を対象に、
コンピューターシステムが発見・識別・管理に必要になる情報と、その呼称について、プロジェクトを横断して選定する。
以下、空セルは同上を示す。

| Field | Reference | IRI |
|-|-|-|
| created | Dublin Core Metadata Initiative Terms[^1] | http://purl.org/dc/terms/created |
| creator | | http://purl.org/dc/terms/creator |
| identifier | | http://purl.org/dc/terms/identifier | 
| modified | | http://purl.org/dc/terms/modified |
| title | | http://purl.org/dc/terms/title |

| Value | Reference | IRI |
|-|-|-|
| integer | W3C XML Schema Definition Language Datatypes[^2] | http://www.w3.org/2001/XMLSchema#integer |
| integer >=0 | | http://www.w3.org/2001/XMLSchema#nonNegativeInteger |
| integer >0 | | http://www.w3.org/2001/XMLSchema#positiveInteger |
| float (decimal) | | http://www.w3.org/2001/XMLSchema#decimal |
| float (binary64) | | http://www.w3.org/2001/XMLSchema#double |
| `name <email@address.com>` | RFC 5322 | https://www.rfc-editor.org/rfc/rfc5322#section-3.4 |

# JSON-LD export

```json
{
    "@context": {
        "dcterms": "http://purl.org/dc/terms/",
        "xsd": "http://www.w3.org/2001/XMLSchema#",
        "created": {
            "@id": "dcterms:created",
            "@type": "docterms:W3CDTF"
        }
        "creator": { 
            "@id": "dcterms:creator", 
            "@type": "https://www.rfc-editor.org/rfc/rfc5322#section-3.4" 
        },
        "identifier": {
            "@id": "dcterms:identifier", 
            "@type": "xsd:hexBinary"
        },
        "modified": {
            "@id": "docterms:modified",
            "@type": "docterms:W3CDTF"
        }
    },
    "created": "2026-11-29",
    "creator": "Andyou <andyou@animagram.jp>",
    "identifier": "2161826296292531075989349983556059638",
    "modified": "2026-11-29"
}
```

# References

[^1]: [Dublin Core Metadata Initiative Terms](https://www.dublincore.org/specifications/dublin-core/dcmi-terms/) 
[^2]: [W3C XML Schema Definition Language (XSD) 1.1 Part 2: Datatypes](https://www.w3.org/TR/2012/REC-xmlschema11-2-20120405/)