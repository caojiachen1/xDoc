// Java side of the differential oracle.
//
// It drives the real GROBID classes on an ALTO file and dumps everything the
// Rust port needs to reproduce, so a divergence can be attributed to one method
// instead of "the output looks different".
//
// Build:
//   javac -cp grobid-core-0.9.1-onejar.jar -d classes JavaOracle.java
// Run:
//   java -cp "classes;grobid-core-0.9.1-onejar.jar" JavaOracle \
//        -gH <grobid-home> -pdf <file.pdf> -alto <file.xml> -out <file.json> [-blocks N]
//
// The feature block comes from `HeaderParser.getSectionHeaderFeatured` and the
// label sequence from the header Wapiti model, i.e. exactly the two units the
// Rust side reimplements. Segmentation is deliberately bypassed: the caller
// passes the block range explicitly, so the comparison stays a unit test.

import java.io.File;
import java.io.PrintWriter;
import java.io.StringWriter;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.SortedSet;
import java.util.TreeSet;

import org.apache.commons.lang3.tuple.Pair;

import org.grobid.core.document.Document;
import org.grobid.core.document.DocumentPiece;
import org.grobid.core.document.DocumentPointer;
import org.grobid.core.document.DocumentSource;
import org.grobid.core.engines.EngineParsers;
import org.grobid.core.engines.HeaderParser;
import org.grobid.core.engines.MonographParser;
import org.grobid.core.layout.Block;
import org.grobid.core.layout.GraphicObject;
import org.grobid.core.layout.LayoutToken;
import org.grobid.core.main.GrobidHomeFinder;
import org.grobid.core.sax.PDFALTOSaxHandler;
import org.grobid.core.utilities.GrobidProperties;
import org.grobid.core.engines.config.GrobidAnalysisConfig;

import javax.xml.parsers.SAXParser;
import javax.xml.parsers.SAXParserFactory;

public class JavaOracle {

    public static void main(String[] args) throws Exception {
        String grobidHome = null;
        String altoPath = null;
        String pdfPath = null;
        String outPath = null;
        String refsPath = null;
        int maxBlocks = 8;
        String mode = "header";

        for (int i = 0; i < args.length - 1; i++) {
            switch (args[i]) {
                case "-gH": grobidHome = args[i + 1]; break;
                case "-alto": altoPath = args[i + 1]; break;
                case "-pdf": pdfPath = args[i + 1]; break;
                case "-out": outPath = args[i + 1]; break;
                case "-refs": refsPath = args[i + 1]; break;
                case "-mode": mode = args[i + 1]; break;
                case "-blocks": maxBlocks = Integer.parseInt(args[i + 1]); break;
                default: break;
            }
        }
        if (grobidHome == null || altoPath == null || pdfPath == null || outPath == null) {
            System.err.println("usage: JavaOracle -gH <home> -pdf <file.pdf> -alto <alto.xml> -out <out.json> [-blocks N]");
            System.exit(2);
        }

        GrobidProperties.getInstance(new GrobidHomeFinder(java.util.Arrays.asList(grobidHome)));
        // The shipping onejar excludes LibraryLoader, so load libwapiti the way it
        // would: the SWIG JNI bridge needs the shared library on the class loader.
        System.load(new File(grobidHome, "lib/win-64/libwapiti.dll").getAbsolutePath());

        File pdf = new File(pdfPath);
        // Build the Document on the exact ALTO the Rust side consumes: the SAX
        // handler run through `addTokenizedDocument` is the same path
        // Segmentation/FullTextParser use, minus segmentation.
        Document doc = org.grobid.core.document.AltoDocumentFactory.open(new File(altoPath));
        doc.addTokenizedDocument(GrobidAnalysisConfig.defaultInstance());

        List<Block> blocks = doc.getBlocks();
        if (blocks == null || blocks.isEmpty()) {
            throw new IllegalStateException("ALTO produced no blocks");
        }

        if ("datelabels".equals(mode)) {
            java.util.List<String> dateBlocks = new java.util.ArrayList<>();
            for (LayoutToken token : doc.getTokenizations()) {
                if (!" ".equals(token.getText()) && !"\n".equals(token.getText())) {
                    dateBlocks.add(token.getText().replaceAll("[ \n]", "") + " <date>");
                }
            }
            String features = org.grobid.core.features.FeaturesVectorDate.addFeaturesDate(dateBlocks);
            org.grobid.core.engines.DateParser parser = new org.grobid.core.engines.DateParser();
            java.lang.reflect.Method method = org.grobid.core.engines.AbstractParser.class
                    .getDeclaredMethod("labelAndCapture", String.class,
                            org.grobid.core.engines.config.GrobidAnalysisConfig.class);
            method.setAccessible(true);
            String labelled = (String) method.invoke(parser, features, null);
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"labels\":\"");
            for (int i = 0; i < labelled.length(); i++) {
                char c = labelled.charAt(i);
                switch (c) {
                    case '"': sb.append("\\\""); break;
                    case '\\': sb.append("\\\\"); break;
                    case '\n': sb.append("\\n"); break;
                    case '\r': sb.append("\\r"); break;
                    case '\t': sb.append("\\t"); break;
                    default:
                        if (c < 0x20) {
                            sb.append(String.format("\\u%04x", (int) c));
                        } else {
                            sb.append(c);
                        }
                }
            }
            sb.append("\"}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("datefeatures".equals(mode)) {
            java.util.List<String> dateBlocks = new java.util.ArrayList<>();
            for (LayoutToken token : doc.getTokenizations()) {
                if (!" ".equals(token.getText()) && !"\n".equals(token.getText())) {
                    dateBlocks.add(token.getText().replaceAll("[ \n]", "") + " <date>");
                }
            }
            String features = org.grobid.core.engines.label.TaggingLabels.class != null
                    ? org.grobid.core.features.FeaturesVectorDate.addFeaturesDate(dateBlocks) : null;
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"features\":\"");
            for (int i = 0; i < features.length(); i++) {
                char c = features.charAt(i);
                switch (c) {
                    case '"': sb.append("\\\""); break;
                    case '\\': sb.append("\\\\"); break;
                    case '\n': sb.append("\\n"); break;
                    case '\r': sb.append("\\r"); break;
                    case '\t': sb.append("\\t"); break;
                    default:
                        if (c < 0x20) {
                            sb.append(String.format("\\u%04x", (int) c));
                        } else {
                            sb.append(c);
                        }
                }
            }
            sb.append("\"}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("namelabels".equals(mode)) {
            java.util.List<LayoutToken> tokens = doc.getTokenizations();
            java.util.List<org.grobid.core.utilities.OffsetPosition> titles =
                    org.grobid.core.lexicon.Lexicon.getInstance().tokenPositionsPersonTitle(tokens);
            java.util.List<org.grobid.core.utilities.OffsetPosition> suffixes =
                    org.grobid.core.lexicon.Lexicon.getInstance().tokenPositionsPersonSuffix(tokens);
            String features = org.grobid.core.features.FeaturesVectorName.addFeaturesName(
                    tokens, null, titles, suffixes);
            org.grobid.core.engines.tagging.GenericTagger tagger =
                    org.grobid.core.engines.tagging.TaggerFactory.getTagger(org.grobid.core.GrobidModels.NAMES_HEADER);
            String labelled = tagger.label(features);
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"labels\":\"");
            for (int i = 0; i < labelled.length(); i++) {
                char c = labelled.charAt(i);
                switch (c) {
                    case '"': sb.append("\\\""); break;
                    case '\\': sb.append("\\\\"); break;
                    case '\n': sb.append("\\n"); break;
                    case '\r': sb.append("\\r"); break;
                    case '\t': sb.append("\\t"); break;
                    default:
                        if (c < 0x20) {
                            sb.append(String.format("\\u%04x", (int) c));
                        } else {
                            sb.append(c);
                        }
                }
            }
            sb.append("\"}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("nameclusters".equals(mode)) {
            java.util.List<LayoutToken> tokens = doc.getTokenizations();
            java.util.List<org.grobid.core.utilities.OffsetPosition> titles =
                    org.grobid.core.lexicon.Lexicon.getInstance().tokenPositionsPersonTitle(tokens);
            java.util.List<org.grobid.core.utilities.OffsetPosition> suffixes =
                    org.grobid.core.lexicon.Lexicon.getInstance().tokenPositionsPersonSuffix(tokens);
            String features = org.grobid.core.features.FeaturesVectorName.addFeaturesName(
                    tokens, null, titles, suffixes);
            org.grobid.core.engines.tagging.GenericTagger tagger =
                    org.grobid.core.engines.tagging.TaggerFactory.getTagger(org.grobid.core.GrobidModels.NAMES_HEADER);
            String labelled = tagger.label(features);
            org.grobid.core.tokenization.TaggingTokenClusteror clusteror =
                    new org.grobid.core.tokenization.TaggingTokenClusteror(
                            org.grobid.core.GrobidModels.NAMES_HEADER, labelled, tokens);
            StringBuilder sb = new StringBuilder(1 << 20);
            sb.append("[");
            boolean firstCluster = true;
            for (org.grobid.core.tokenization.TaggingTokenCluster cluster : clusteror.cluster()) {
                String text = org.grobid.core.utilities.LayoutTokensUtil.toText(cluster.concatTokens());
                if (!firstCluster) {
                    sb.append(",");
                }
                firstCluster = false;
                sb.append("{\"l\":").append(quote(cluster.getTaggingLabel().getLabel()));
                sb.append(",\"t\":").append(quote(org.apache.commons.lang3.StringUtils.normalizeSpace(text)));
                sb.append("}");
            }
            sb.append("]");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("namefeatures".equals(mode)) {
            java.util.List<LayoutToken> tokens = doc.getTokenizations();
            java.util.List<org.grobid.core.utilities.OffsetPosition> titles =
                    org.grobid.core.lexicon.Lexicon.getInstance().tokenPositionsPersonTitle(tokens);
            java.util.List<org.grobid.core.utilities.OffsetPosition> suffixes =
                    org.grobid.core.lexicon.Lexicon.getInstance().tokenPositionsPersonSuffix(tokens);
            String features = org.grobid.core.features.FeaturesVectorName.addFeaturesName(
                    tokens, null, titles, suffixes);
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"features\":\"");
            for (int i = 0; i < features.length(); i++) {
                char c = features.charAt(i);
                switch (c) {
                    case '"': sb.append("\\\""); break;
                    case '\\': sb.append("\\\\"); break;
                    case '\n': sb.append("\\n"); break;
                    case '\r': sb.append("\\r"); break;
                    case '\t': sb.append("\\t"); break;
                    default:
                        if (c < 0x20) {
                            sb.append(String.format("\\u%04x", (int) c));
                        } else {
                            sb.append(c);
                        }
                }
            }
            sb.append("\"}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("funding".equals(mode) || "fundingfeatures".equals(mode)) {
            java.util.List<String> texts = java.nio.file.Files.readAllLines(
                    new File(refsPath).toPath(), java.nio.charset.StandardCharsets.UTF_8);
            java.lang.reflect.Constructor<?> fundingConstructor =
                    org.grobid.core.engines.FundingAcknowledgementParser.class.getDeclaredConstructor();
            fundingConstructor.setAccessible(true);
            org.grobid.core.engines.FundingAcknowledgementParser parser =
                    (org.grobid.core.engines.FundingAcknowledgementParser) fundingConstructor.newInstance();
            org.grobid.core.analyzers.GrobidDefaultAnalyzer analyzer =
                    org.grobid.core.analyzers.GrobidDefaultAnalyzer.getInstance();
            org.grobid.core.lexicon.Lexicon lexicon = org.grobid.core.lexicon.Lexicon.getInstance();
            java.lang.reflect.Method labelMethod = org.grobid.core.engines.AbstractParser.class
                    .getDeclaredMethod("labelAndCapture", String.class,
                            org.grobid.core.engines.config.GrobidAnalysisConfig.class);
            labelMethod.setAccessible(true);
            java.lang.reflect.Method extractionMethod = org.grobid.core.engines.FundingAcknowledgementParser.class
                    .getDeclaredMethod("getExtractionResult", java.util.List.class, String.class);
            extractionMethod.setAccessible(true);
            StringBuilder sb = new StringBuilder(1 << 18);
            sb.append("{\"records\":[");
            boolean firstRecord = true;
            for (String raw : texts) {
                if (raw.trim().isEmpty()) continue;
                String text = org.grobid.core.utilities.UnicodeUtil.normaliseText(raw);
                java.util.List<LayoutToken> tokens = analyzer.tokenizeWithLayoutToken(text);
                String features = org.grobid.core.features.FeaturesVectorFunding.addFeatures(tokens, null);
                String labelled = (String) labelMethod.invoke(parser, features, null);
                if ("fundingfeatures".equals(mode)) {
                    if (!firstRecord) sb.append(",");
                    firstRecord = false;
                    sb.append("{\"features\":").append(quote(features));
                    sb.append(",\"labels\":").append(quote(labelled)).append("}");
                    continue;
                }
                Object pair = extractionMethod.invoke(parser, tokens, labelled);
                java.util.List<?> annotations = (java.util.List<?>) pair.getClass().getField("left").get(pair);
                Object parsed = pair.getClass().getField("right").get(pair);
                if (!firstRecord) sb.append(",");
                firstRecord = false;
                sb.append("{\"features\":").append(quote(features));
                sb.append(",\"labels\":").append(quote(labelled));
                sb.append(",\"annotations\":[");
                boolean firstAnnotation = true;
                for (Object annotation : annotations) {
                    if (!firstAnnotation) sb.append(",");
                    firstAnnotation = false;
                    java.lang.reflect.Method getNode = annotation.getClass().getMethod("getAnnotationNode");
                    java.lang.reflect.Method getPos = annotation.getClass().getMethod("getOffsetPosition");
                    nu.xom.Element node = (nu.xom.Element) getNode.invoke(annotation);
                    org.grobid.core.utilities.OffsetPosition pos =
                            (org.grobid.core.utilities.OffsetPosition) getPos.invoke(annotation);
                    sb.append("{\"kind\":").append(quote(node.getAttributeValue("type")));
                    sb.append(",\"subtype\":").append(quote(node.getAttributeValue("subtype")));
                    sb.append(",\"text\":").append(quote(node.getValue()));
                    sb.append(",\"start\":").append(pos.start);
                    sb.append(",\"end\":").append(pos.end).append("}");
                }
                sb.append("],\"fundings\":[");
                java.lang.reflect.Method getFundings = parsed.getClass().getMethod("getFundings");
                java.util.List<?> fundings = (java.util.List<?>) getFundings.invoke(parsed);
                boolean firstFunding = true;
                for (Object funding : fundings) {
                    if (!firstFunding) sb.append(",");
                    firstFunding = false;
                    java.lang.reflect.Method getFunder = funding.getClass().getMethod("getFunder");
                    Object funder = getFunder.invoke(funding);
                    sb.append("{\"funder\":");
                    if (funder == null) {
                        sb.append("null");
                    } else {
                        sb.append("{\"fullName\":")
                                .append(quote((String) funder.getClass().getMethod("getFullName").invoke(funder)));
                        sb.append(",\"abbreviatedName\":")
                                .append(quote((String) funder.getClass().getMethod("getAbbreviatedName").invoke(funder)))
                                .append("}");
                    }
                    sb.append(",\"grantNumber\":")
                            .append(quote((String) funding.getClass().getMethod("getGrantNumber").invoke(funding)));
                    sb.append(",\"grantName\":")
                            .append(quote((String) funding.getClass().getMethod("getGrantName").invoke(funding)));
                    sb.append(",\"programFullName\":")
                            .append(quote((String) funding.getClass().getMethod("getProgramFullName").invoke(funding)));
                    sb.append(",\"programAbbreviatedName\":")
                            .append(quote((String) funding.getClass().getMethod("getProgramAbbreviatedName").invoke(funding)));
                    sb.append(",\"projectFullName\":")
                            .append(quote((String) funding.getClass().getMethod("getProjectFullName").invoke(funding)));
                    sb.append(",\"projectAbbreviatedName\":")
                            .append(quote((String) funding.getClass().getMethod("projectAbbreviatedName").invoke(funding)));
                    sb.append(",\"url\":")
                            .append(quote((String) funding.getClass().getMethod("getUrl").invoke(funding)))
                            .append("}");
                }
                sb.append("],\"persons\":[");
                java.lang.reflect.Method getPersons = parsed.getClass().getMethod("getPersons");
                java.util.List<?> persons = (java.util.List<?>) getPersons.invoke(parsed);
                boolean firstPerson = true;
                for (Object person : persons) {
                    if (!firstPerson) sb.append(",");
                    firstPerson = false;
                    sb.append("{\"rawName\":")
                            .append(quote((String) person.getClass().getMethod("getRawName").invoke(person)))
                            .append("}");
                }
                sb.append("],\"affiliations\":[");
                java.lang.reflect.Method getAffiliations = parsed.getClass().getMethod("getAffiliations");
                java.util.List<?> affiliations = (java.util.List<?>) getAffiliations.invoke(parsed);
                boolean firstAffiliation = true;
                for (Object affiliation : affiliations) {
                    if (!firstAffiliation) sb.append(",");
                    firstAffiliation = false;
                    sb.append("{\"affiliationString\":")
                            .append(quote((String) affiliation.getClass().getMethod("getAffiliationString").invoke(affiliation)));
                    sb.append(",\"rawAffiliationString\":")
                            .append(quote((String) affiliation.getClass().getMethod("getRawAffiliationString").invoke(affiliation)));
                    sb.append(",\"isInfrastructure\":")
                            .append((Boolean) affiliation.getClass().getMethod("isInfrastructure").invoke(affiliation))
                            .append("}");
                }
                sb.append("]}");
            }
            sb.append("]}");
            java.nio.file.Files.write(new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("citationprocess".equals(mode)) {
            java.util.List<String> refs = java.nio.file.Files.readAllLines(
                    new File(refsPath).toPath(), java.nio.charset.StandardCharsets.UTF_8);
            org.grobid.core.engines.CitationParser parser =
                    new org.grobid.core.engines.CitationParser(new org.grobid.core.engines.EngineParsers());
            java.util.List<org.grobid.core.data.BiblioItem> items = parser.processingStringMultiple(refs, 0);
            StringBuilder sb = new StringBuilder(1 << 20);
            sb.append("{\"records\":[");
            boolean first = true;
            if (items != null) {
                for (org.grobid.core.data.BiblioItem item : items) {
                    if (!first) sb.append(",");
                    first = false;
                    if (item == null) {
                        sb.append("null");
                        continue;
                    }
                    sb.append("{\"title\":").append(quote(item.getTitle()));
                    sb.append(",\"authors\":").append(quote(item.getAuthors()));
                    sb.append(",\"journal\":").append(quote(item.getJournal()));
                    sb.append(",\"bookTitle\":").append(quote(item.getBookTitle()));
                    sb.append(",\"serieTitle\":").append(quote(item.getSerieTitle()));
                    sb.append(",\"volume\":").append(quote(item.getVolumeBlock()));
                    sb.append(",\"issue\":").append(quote(item.getIssue()));
                    sb.append(",\"pages\":").append(quote(item.getPageRange()));
                    sb.append(",\"publisher\":").append(quote(item.getPublisher()));
                    sb.append(",\"date\":").append(quote(item.getPublicationDate()));
                    sb.append(",\"normalizedDate\":")
                            .append(quote(item.getNormalizedPublicationDate() == null ? null
                                    : item.getNormalizedPublicationDate().toString()));
                    sb.append(",\"location\":").append(quote(item.getLocation()));
                    sb.append(",\"institution\":").append(quote(item.getInstitution()));
                    sb.append(",\"editors\":").append(quote(item.getEditors()));
                    sb.append(",\"collaboration\":").append(quote(item.getCollaboration()));
                    sb.append(",\"note\":").append(quote(item.getNote()));
                    sb.append(",\"doi\":").append(quote(item.getDOI()));
                    sb.append(",\"arxiv\":").append(quote(item.getArXivId()));
                    sb.append(",\"web\":").append(quote(item.getWeb()));
                    sb.append(",\"reference\":").append(quote(item.getReference()));
                    sb.append(",\"originalAuthors\":").append(quote(item.getOriginalAuthors()));
                    sb.append(",\"originalEditors\":").append(quote(item.getOriginalEditors()));
                    sb.append(",\"fullAuthors\":");
                    java.util.List<org.grobid.core.data.Person> fullAuthors = item.getFullAuthors();
                    if (fullAuthors == null) {
                        sb.append("null");
                    } else {
                        sb.append("[");
                        boolean firstAuthor = true;
                        for (org.grobid.core.data.Person person : fullAuthors) {
                            if (!firstAuthor) sb.append(",");
                            firstAuthor = false;
                            sb.append("{\"firstName\":").append(quote(person.getFirstName()));
                            sb.append(",\"middleName\":").append(quote(person.getMiddleName()));
                            sb.append(",\"lastName\":").append(quote(person.getLastName()));
                            sb.append(",\"title\":").append(quote(person.getTitle()));
                            sb.append(",\"suffix\":").append(quote(person.getSuffix()));
                            sb.append("}");
                        }
                        sb.append("]");
                    }
                    sb.append(",\"fullEditors\":");
                    java.util.List<org.grobid.core.data.Person> fullEditors = item.getFullEditors();
                    if (fullEditors == null) {
                        sb.append("null");
                    } else {
                        sb.append("[");
                        boolean firstEditor = true;
                        for (org.grobid.core.data.Person person : fullEditors) {
                            if (!firstEditor) sb.append(",");
                            firstEditor = false;
                            sb.append("{\"firstName\":").append(quote(person.getFirstName()));
                            sb.append(",\"middleName\":").append(quote(person.getMiddleName()));
                            sb.append(",\"lastName\":").append(quote(person.getLastName()));
                            sb.append(",\"title\":").append(quote(person.getTitle()));
                            sb.append(",\"suffix\":").append(quote(person.getSuffix()));
                            sb.append("}");
                        }
                        sb.append("]");
                    }
                    sb.append("}");
                }
            }
            sb.append("]}");
            java.nio.file.Files.write(new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("citation".equals(mode) || "citationfeatures".equals(mode)) {
            java.util.List<String> refs = java.nio.file.Files.readAllLines(
                    new File(refsPath).toPath(), java.nio.charset.StandardCharsets.UTF_8);
            org.grobid.core.engines.CitationParser parser =
                    new org.grobid.core.engines.CitationParser(new org.grobid.core.engines.EngineParsers());
            org.grobid.core.lexicon.Lexicon lexicon = org.grobid.core.lexicon.Lexicon.getInstance();
            org.grobid.core.analyzers.GrobidDefaultAnalyzer analyzer =
                    org.grobid.core.analyzers.GrobidDefaultAnalyzer.getInstance();
            java.util.List<java.util.List<LayoutToken>> tokenList = new java.util.ArrayList<>();
            StringBuilder featuredInput = new StringBuilder();
            for (String ref : refs) {
                String input = org.grobid.core.utilities.UnicodeUtil.normaliseText(ref);
                input = org.grobid.core.utilities.TextUtilities.removeLeadingAndTrailingChars(
                        input, "[({.,])}: \n", " \n");
                java.util.List<LayoutToken> tokens;
                if (input.trim().isEmpty()) {
                    tokens = new java.util.ArrayList<>();
                } else {
                    tokens = analyzer.tokenizeWithLayoutToken(input);
                    tokens = analyzer.retokenizeSubdigitsFromLayoutToken(tokens);
                }
                tokenList.add(tokens);
                if (!tokens.isEmpty()) {
                    java.util.List<org.grobid.core.utilities.OffsetPosition> journals =
                            lexicon.tokenPositionsJournalNames(tokens);
                    java.util.List<org.grobid.core.utilities.OffsetPosition> abbrevJournals =
                            lexicon.tokenPositionsAbbrevJournalNames(tokens);
                    java.util.List<org.grobid.core.utilities.OffsetPosition> conferences =
                            lexicon.tokenPositionsConferenceNames(tokens);
                    java.util.List<org.grobid.core.utilities.OffsetPosition> publishers =
                            lexicon.tokenPositionsPublisherNames(tokens);
                    java.util.List<org.grobid.core.utilities.OffsetPosition> locations =
                            lexicon.tokenPositionsLocationNames(tokens);
                    java.util.List<org.grobid.core.utilities.OffsetPosition> collaborations =
                            lexicon.tokenPositionsCollaborationNames(tokens);
                    java.util.List<org.grobid.core.utilities.OffsetPosition> identifiers =
                            lexicon.tokenPositionsIdentifierPattern(tokens);
                    java.util.List<org.grobid.core.utilities.OffsetPosition> urls =
                            lexicon.tokenPositionsUrlPattern(tokens);
                    featuredInput.append(org.grobid.core.features.FeaturesVectorCitation
                            .addFeaturesCitation(tokens, null, journals, abbrevJournals, conferences,
                                    publishers, locations, collaborations, identifiers, urls));
                    featuredInput.append("\n\n");
                }
            }
            if (featuredInput.length() == 0) {
                java.nio.file.Files.write(new File(outPath).toPath(),
                        "{\"features\":\"\",\"records\":[]}".getBytes(java.nio.charset.StandardCharsets.UTF_8));
                return;
            }
            java.lang.reflect.Method labelMethod = org.grobid.core.engines.AbstractParser.class
                    .getDeclaredMethod("labelAndCapture", String.class,
                            org.grobid.core.engines.config.GrobidAnalysisConfig.class);
            labelMethod.setAccessible(true);
            String labelled = (String) labelMethod.invoke(parser, featuredInput.toString(), null);
            if ("citationfeatures".equals(mode)) {
                StringBuilder sb = new StringBuilder(1 << 22);
                sb.append("{\"features\":").append(quote(featuredInput.toString()))
                        .append(",\"labels\":").append(quote(labelled)).append("}");
                java.nio.file.Files.write(new File(outPath).toPath(),
                        sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
                return;
            }
            String[] citationBlocks = labelled.split("\n\n");
            StringBuilder sb = new StringBuilder(1 << 18);
            sb.append("{\"records\":[");
            int blockIndex = 0;
            boolean firstRecord = true;
            for (java.util.List<LayoutToken> tokens : tokenList) {
                if (tokens.isEmpty()) {
                    continue;
                }
                String block = citationBlocks[blockIndex++];
                org.grobid.core.data.BiblioItem item = parser.resultExtractionLayoutTokens(block, true, tokens);
                if (!firstRecord) sb.append(",");
                firstRecord = false;
                sb.append("{\"title\":").append(quote(item.getTitle()));
                sb.append(",\"authors\":").append(quote(item.getAuthors()));
                sb.append(",\"journal\":").append(quote(item.getJournal()));
                sb.append(",\"bookTitle\":").append(quote(item.getBookTitle()));
                sb.append(",\"serieTitle\":").append(quote(item.getSerieTitle()));
                sb.append(",\"volume\":").append(quote(item.getVolumeBlock()));
                sb.append(",\"issue\":").append(quote(item.getIssue()));
                sb.append(",\"pages\":").append(quote(item.getPageRange()));
                sb.append(",\"publisher\":").append(quote(item.getPublisher()));
                sb.append(",\"date\":").append(quote(item.getPublicationDate()));
                sb.append(",\"location\":").append(quote(item.getLocation()));
                sb.append(",\"institution\":").append(quote(item.getInstitution()));
                sb.append(",\"editors\":").append(quote(item.getEditors()));
                sb.append(",\"collaboration\":").append(quote(item.getCollaboration()));
                sb.append(",\"note\":").append(quote(item.getNote()));
                sb.append(",\"doi\":").append(quote(item.getDOI()));
                sb.append(",\"arxiv\":").append(quote(item.getArXivId()));
                sb.append(",\"web\":").append(quote(item.getWeb()));
                sb.append("}");
            }
            sb.append("]}");
            java.nio.file.Files.write(new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("affiliationclusters".equals(mode)) {
            org.grobid.core.engines.AffiliationAddressParser parser =
                    new org.grobid.core.engines.AffiliationAddressParser();
            java.util.List<java.util.List<LayoutToken>> segments =
                    java.util.Collections.singletonList(doc.getTokenizations());
            java.lang.reflect.Method blocksMethod = org.grobid.core.engines.AffiliationAddressParser.class
                    .getDeclaredMethod("getAffiliationBlocksFromSegments", java.util.List.class);
            blocksMethod.setAccessible(true);
            @SuppressWarnings("unchecked")
            java.util.List<String> affiliationBlocks =
                    (java.util.List<String>) blocksMethod.invoke(null, segments);
            java.util.List<java.util.List<LayoutToken>> allTokens = new java.util.ArrayList<>();
            allTokens.add(doc.getTokenizations());
            java.util.List<java.util.List<org.grobid.core.utilities.OffsetPosition>> places =
                    new java.util.ArrayList<>();
            java.util.List<java.util.List<org.grobid.core.utilities.OffsetPosition>> countries =
                    new java.util.ArrayList<>();
            places.add(parser.lexicon.tokenPositionsLocationNames(doc.getTokenizations()));
            countries.add(parser.lexicon.tokenPositionsCountryNames(doc.getTokenizations()));
            String features = org.grobid.core.features.FeaturesVectorAffiliationAddress
                    .addFeaturesAffiliationAddress(affiliationBlocks, allTokens, places, countries);
            java.lang.reflect.Method labelMethod = org.grobid.core.engines.AbstractParser.class
                    .getDeclaredMethod("labelAndCapture", String.class,
                            org.grobid.core.engines.config.GrobidAnalysisConfig.class);
            labelMethod.setAccessible(true);
            String labelled = (String) labelMethod.invoke(parser, features, null);
            org.grobid.core.tokenization.TaggingTokenClusteror clusteror =
                    new org.grobid.core.tokenization.TaggingTokenClusteror(
                            org.grobid.core.GrobidModels.AFFILIATION_ADDRESS, labelled,
                            doc.getTokenizations());
            StringBuilder sb = new StringBuilder(1 << 18);
            sb.append("[");
            int ci = 0;
            for (org.grobid.core.tokenization.TaggingTokenCluster cluster : clusteror.cluster()) {
                if (cluster == null) {
                    continue;
                }
                java.util.List<LayoutToken> ct = cluster.concatTokens();
                String text = org.grobid.core.utilities.LayoutTokensUtil
                        .normalizeText(org.grobid.core.utilities.LayoutTokensUtil.toText(ct));
                if (ci++ > 0) {
                    sb.append(",");
                }
                LayoutToken first = ct.isEmpty() ? null : ct.get(0);
                LayoutToken last = ct.isEmpty() ? null : ct.get(ct.size() - 1);
                int firstOffset = first == null ? -1 : first.getOffset();
                int lastEnd = last == null ? -1
                        : last.getOffset() + (last.getText() == null ? 0 : last.getText().length());
                double lastY = last == null ? -1 : last.getY();
                int lastPage = last == null ? -1 : last.getPage();
                sb.append("{\"label\":").append(quote(cluster.getTaggingLabel().getLabel()));
                sb.append(",\"text\":").append(quote(text));
                sb.append(",\"n\":").append(ct.size());
                sb.append(",\"firstOffset\":").append(firstOffset);
                sb.append(",\"lastEnd\":").append(lastEnd);
                sb.append(",\"lastY\":").append(lastY);
                sb.append(",\"lastPage\":").append(lastPage);
                sb.append("}");
            }
            sb.append("]");
            java.nio.file.Files.write(new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("affiliation".equals(mode) || "affiliationfeatures".equals(mode)) {
            org.grobid.core.engines.AffiliationAddressParser parser =
                    new org.grobid.core.engines.AffiliationAddressParser();
            java.util.List<java.util.List<LayoutToken>> segments =
                    java.util.Collections.singletonList(doc.getTokenizations());

            if ("affiliationfeatures".equals(mode)) {
                java.lang.reflect.Method blocksMethod = org.grobid.core.engines.AffiliationAddressParser.class
                        .getDeclaredMethod("getAffiliationBlocksFromSegments", java.util.List.class);
                blocksMethod.setAccessible(true);
                @SuppressWarnings("unchecked")
                java.util.List<String> affiliationBlocks =
                        (java.util.List<String>) blocksMethod.invoke(null, segments);
                java.util.List<java.util.List<LayoutToken>> allTokens = new java.util.ArrayList<>();
                allTokens.add(doc.getTokenizations());
                java.util.List<java.util.List<org.grobid.core.utilities.OffsetPosition>> places =
                        new java.util.ArrayList<>();
                java.util.List<java.util.List<org.grobid.core.utilities.OffsetPosition>> countries =
                        new java.util.ArrayList<>();
                places.add(parser.lexicon.tokenPositionsLocationNames(doc.getTokenizations()));
                countries.add(parser.lexicon.tokenPositionsCountryNames(doc.getTokenizations()));
                String features = org.grobid.core.features.FeaturesVectorAffiliationAddress
                        .addFeaturesAffiliationAddress(affiliationBlocks, allTokens, places, countries);
                java.lang.reflect.Method labelMethod = org.grobid.core.engines.AbstractParser.class
                        .getDeclaredMethod("labelAndCapture", String.class,
                                org.grobid.core.engines.config.GrobidAnalysisConfig.class);
                labelMethod.setAccessible(true);
                String labelled = (String) labelMethod.invoke(parser, features, null);
                StringBuilder sb = new StringBuilder(1 << 22);
                sb.append("{\"features\":").append(quote(features));
                sb.append(",\"labels\":").append(quote(labelled)).append("}");
                java.nio.file.Files.write(new File(outPath).toPath(),
                        sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
                return;
            }

            java.util.List<org.grobid.core.data.Affiliation> affiliations =
                    parser.processingLayoutTokens(segments);
            StringBuilder sb = new StringBuilder(1 << 16);
            sb.append("[");
            if (affiliations != null) {
                for (int i = 0; i < affiliations.size(); i++) {
                    org.grobid.core.data.Affiliation a = affiliations.get(i);
                    if (i > 0) {
                        sb.append(",");
                    }
                    sb.append("{\"marker\":").append(quote(a.getMarker()));
                    sb.append(",\"institutions\":").append(quoteList(a.getInstitutions()));
                    sb.append(",\"departments\":").append(quoteList(a.getDepartments()));
                    sb.append(",\"laboratories\":").append(quoteList(a.getLaboratories()));
                    sb.append(",\"country\":").append(quote(a.getCountry()));
                    sb.append(",\"postCode\":").append(quote(a.getPostCode()));
                    sb.append(",\"postBox\":").append(quote(a.getPostBox()));
                    sb.append(",\"region\":").append(quote(a.getRegion()));
                    sb.append(",\"settlement\":").append(quote(a.getSettlement()));
                    sb.append(",\"addrLine\":").append(quote(a.getAddrLine()));
                    sb.append(",\"raw\":").append(quote(a.getRawAffiliationString()));
                    sb.append("}");
                }
            }
            sb.append("]");
            java.nio.file.Files.write(new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("author".equals(mode)) {
            org.grobid.core.engines.AuthorParser parser = new org.grobid.core.engines.AuthorParser();
            java.util.List<org.grobid.core.data.Person> persons =
                    parser.processingHeaderWithLayoutTokens(doc.getTokenizations(), null);
            StringBuilder sb = new StringBuilder(1 << 16);
            sb.append("[");
            if (persons != null) {
                for (int i = 0; i < persons.size(); i++) {
                    org.grobid.core.data.Person person = persons.get(i);
                    if (i > 0) {
                        sb.append(",");
                    }
                    sb.append("{\"first\":").append(quote(person.getFirstName()));
                    sb.append(",\"middle\":").append(quote(person.getMiddleName()));
                    sb.append(",\"last\":").append(quote(person.getLastName()));
                    sb.append(",\"title\":").append(quote(person.getTitle()));
                    sb.append(",\"suffix\":").append(quote(person.getSuffix()));
                    sb.append(",\"markers\":[");
                    if (person.getMarkers() != null) {
                        for (int k = 0; k < person.getMarkers().size(); k++) {
                            if (k > 0) {
                                sb.append(",");
                            }
                            sb.append(quote(person.getMarkers().get(k)));
                        }
                    }
                    sb.append("]}");
                }
            }
            sb.append("]");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("date".equals(mode)) {
            org.grobid.core.engines.DateParser parser = new org.grobid.core.engines.DateParser();
            java.util.List<org.grobid.core.data.Date> dates = parser.process(doc.getTokenizations());
            StringBuilder sb = new StringBuilder(1 << 16);
            sb.append("[");
            if (dates != null) {
                for (int i = 0; i < dates.size(); i++) {
                    org.grobid.core.data.Date date = dates.get(i);
                    if (i > 0) {
                        sb.append(",");
                    }
                    sb.append("{\"d\":").append(date.getDay());
                    sb.append(",\"m\":").append(date.getMonth());
                    sb.append(",\"y\":").append(date.getYear());
                    sb.append(",\"ds\":").append(quote(date.getDayString()));
                    sb.append(",\"ms\":").append(quote(date.getMonthString()));
                    sb.append(",\"ys\":").append(quote(date.getYearString()));
                    sb.append("}");
                }
            }
            sb.append("]");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("textutils".equals(mode)) {
            java.util.List<String> samples = new java.util.ArrayList<>();
            for (LayoutToken token : doc.getTokenizations()) {
                samples.add(token.t());
            }
            samples.addAll(java.util.Arrays.asList(
                    "A", "AB", "ABC", "ABCD", "AbCd", "aBcDeF", "Hello", "HELLO",
                    "12", "123", "A1", "a1b2", "A.B.C.", "U.S.A.", "e-mail", "co-op",
                    "don't", "\u201Cquoted\u201D", "(bracketed)", "[x]", "a,b;c:d", "na\u00EFve",
                    "\u00DCn\u00EFcode", "The quick brown fox", "  leading", "trailing  ",
                    "@PAGE", "@IMAGE", "x@PAGEy", "\u216B", "\u2460",
                    "\u5B66", "\u4E2D\u6587", "\uFF0C\u3002", "a\tb", "\u2026", "\u00A0", "\u2666",
                    "1.2", "1,2", "Page 3 of 9", "pp. 11-19", "\u2013\u2014", "a b c"));
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("[");
            for (int i = 0; i < samples.size(); i++) {
                String s = samples.get(i);
                if (i > 0) {
                    sb.append(",");
                }
                sb.append("{\"s\":").append(quote(s));
                sb.append(",\"p\":[");
                for (int n = 1; n <= 4; n++) {
                    if (n > 1) {
                        sb.append(",");
                    }
                    sb.append(quote(org.grobid.core.utilities.TextUtilities.prefix(s, n)));
                }
                sb.append("],\"u\":[");
                for (int n = 1; n <= 4; n++) {
                    if (n > 1) {
                        sb.append(",");
                    }
                    sb.append(quote(org.grobid.core.utilities.TextUtilities.suffix(s, n)));
                }
                sb.append("]");
                sb.append(",\"pp\":").append(quote(org.grobid.core.utilities.TextUtilities.punctuationProfile(s)));
                sb.append(",\"fl\":").append(org.grobid.core.utilities.TextUtilities.filterLine(s));
                sb.append(",\"ws\":").append(quote(s.isEmpty() ? "" : org.grobid.core.utilities.TextUtilities.wordShape(s)));
                sb.append(",\"wt\":").append(quote(s.isEmpty() ? "" : org.grobid.core.utilities.TextUtilities.wordShapeTrimmed(s)));
                sb.append(",\"up\":").append(org.grobid.core.utilities.TextUtilities.isAllUpperCase(s));
                sb.append(",\"lo\":").append(org.grobid.core.utilities.TextUtilities.isAllLowerCase(s));
                sb.append(",\"dg\":").append(org.grobid.core.utilities.TextUtilities.test_digit(s));
                sb.append("}");
            }
            sb.append("]");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("figuretrain".equals(mode) || "tabletrain".equals(mode)) {
            java.util.List<java.util.List<LayoutToken>> cases = new java.util.ArrayList<>();
            java.util.List<String> labelsForCase = new java.util.ArrayList<>();
            java.util.List<LayoutToken> tokens = new java.util.ArrayList<>();
            java.util.List<String> labels = new java.util.ArrayList<>();
            for (String line : java.nio.file.Files.readAllLines(new File(refsPath).toPath())) {
                if (line.trim().isEmpty()) {
                    if (!tokens.isEmpty()) {
                        cases.add(tokens);
                        labelsForCase.add(String.join("\n", labels));
                        tokens = new java.util.ArrayList<>();
                        labels = new java.util.ArrayList<>();
                    }
                    continue;
                }
                String[] parts = line.split("\t", 2);
                String text = new String(java.util.HexFormat.of().parseHex(parts[0]),
                        java.nio.charset.StandardCharsets.UTF_8);
                tokens.add(new LayoutToken(text));
                if (parts.length > 1) {
                    labels.add(text + "\t" + parts[1]);
                }
            }
            if (!tokens.isEmpty()) {
                cases.add(tokens);
                labelsForCase.add(String.join("\n", labels));
            }

            Class<?> parserClass = Class.forName(
                    "figuretrain".equals(mode)
                            ? "org.grobid.core.engines.FigureParser"
                            : "org.grobid.core.engines.TableParser");
            java.lang.reflect.Constructor<?> constructor = parserClass.getDeclaredConstructor();
            constructor.setAccessible(true);
            Object parser = constructor.newInstance();
            java.lang.reflect.Method method = parserClass.getDeclaredMethod(
                    "createTrainingData", java.util.List.class, String.class, String.class);
            method.setAccessible(true);

            StringBuilder sb = new StringBuilder();
            sb.append("{\"cases\": [");
            for (int i = 0; i < cases.size(); i++) {
                @SuppressWarnings("unchecked")
                org.apache.commons.lang3.tuple.Pair<String, String> pair =
                        (org.apache.commons.lang3.tuple.Pair<String, String>) method.invoke(
                                parser, cases.get(i), labelsForCase.get(i), "test");
                if (i > 0) sb.append(",");
                sb.append("{\"train\": ").append(quote(pair.getLeft())).append("}");
            }
            sb.append("]}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("figureparse".equals(mode) || "tableparse".equals(mode)) {
            java.util.List<java.util.List<LayoutToken>> cases = new java.util.ArrayList<>();
            java.util.List<String> labelsForCase = new java.util.ArrayList<>();
            java.util.List<LayoutToken> tokens = new java.util.ArrayList<>();
            java.util.List<String> labels = new java.util.ArrayList<>();
            for (String line : java.nio.file.Files.readAllLines(new File(refsPath).toPath())) {
                if (line.trim().isEmpty()) {
                    if (!tokens.isEmpty()) {
                        cases.add(tokens);
                        labelsForCase.add(String.join("\n", labels));
                        tokens = new java.util.ArrayList<>();
                        labels = new java.util.ArrayList<>();
                    }
                    continue;
                }
                String[] parts = line.split("\t", 2);
                String text = new String(java.util.HexFormat.of().parseHex(parts[0]),
                        java.nio.charset.StandardCharsets.UTF_8);
                LayoutToken token = new LayoutToken(text);
                tokens.add(token);
                if (parts.length > 1) {
                    labels.add(text + "\t" + parts[1]);
                }
            }
            if (!tokens.isEmpty()) {
                cases.add(tokens);
                labelsForCase.add(String.join("\n", labels));
            }

            Class<?> parserClass = Class.forName(
                    "figureparse".equals(mode)
                            ? "org.grobid.core.engines.FigureParser"
                            : "org.grobid.core.engines.TableParser");
            java.lang.reflect.Constructor<?> constructor = parserClass.getDeclaredConstructor();
            constructor.setAccessible(true);
            Object parser = constructor.newInstance();
            java.lang.reflect.Method method = parserClass.getDeclaredMethod(
                    "getExtractionResult", java.util.List.class, String.class);
            method.setAccessible(true);

            StringBuilder sb = new StringBuilder();
            sb.append("{\"cases\": [");
            for (int i = 0; i < cases.size(); i++) {
                Object result = method.invoke(parser, cases.get(i), labelsForCase.get(i));
                if (i > 0) sb.append(",");
                sb.append("{\"type\": \"").append(mode).append("\", ");
                if (result instanceof org.grobid.core.data.Figure) {
                    org.grobid.core.data.Figure figure = (org.grobid.core.data.Figure) result;
                    sb.append("\"header\": ").append(quote(figure.getHeader()))
                            .append(", \"caption\": ").append(quote(figure.getCaption()))
                            .append(", \"label\": ").append(quote(figure.getLabel()))
                            .append(", \"content\": ").append(quote(figure.getContent()))
                            .append(", \"layoutTokens\": ")
                            .append(figure.getLayoutTokens().size());
                } else {
                    @SuppressWarnings("unchecked")
                    java.util.List<org.grobid.core.data.Table> tables =
                            (java.util.List<org.grobid.core.data.Table>) result;
                    sb.append("\"tables\": [");
                    for (int j = 0; j < tables.size(); j++) {
                        org.grobid.core.data.Table table = tables.get(j);
                        if (j > 0) sb.append(",");
                        sb.append("{\"header\": ").append(quote(table.getHeader()))
                                .append(", \"caption\": ").append(quote(table.getCaption()))
                                .append(", \"label\": ").append(quote(table.getLabel()))
                                .append(", \"content\": ").append(quote(table.getContent()))
                                .append(", \"note\": ").append(quote(table.getNote()))
                                .append(", \"layoutTokens\": ")
                                .append(table.getLayoutTokens().size())
                                .append("}");
                    }
                    sb.append("]");
                }
                sb.append("}");
            }
            sb.append("]}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("monographfeatures".equals(mode)) {
            doc.produceStatistics();
            // The monograph model is not shipped, so AbstractParser's constructor
            // cannot resolve it. The feature methods only touch the factory and
            // the document, so allocate without running the constructor.
            java.lang.reflect.Field unsafeField =
                    sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
            unsafeField.setAccessible(true);
            sun.misc.Unsafe unsafe = (sun.misc.Unsafe) unsafeField.get(null);
            MonographParser parser =
                    (MonographParser) unsafe.allocateInstance(MonographParser.class);
            java.lang.reflect.Field factoryField =
                    MonographParser.class.getDeclaredField("featureFactory");
            factoryField.setAccessible(true);
            factoryField.set(parser,
                    org.grobid.core.features.FeatureFactory.getInstance());
            String features = parser.getAllBlocksFeatured(doc);
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    ("{\"monograph\": " + quote(features) + "}")
                            .getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("segmentation".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String features = segmentation.getAllLinesFeatured(doc);
            String labelledSeg = segmentation.label(features);
            StringBuilder labelsJson = new StringBuilder();
            labelsJson.append("[");
            String[] labelledLines = labelledSeg.split("\n");
            for (int i = 0; i < labelledLines.length; i++) {
                String[] fields = labelledLines[i].trim().split("\\s+");
                if (i > 0) {
                    labelsJson.append(",");
                }
                labelsJson.append("\"").append(fields[fields.length - 1]).append("\"");
            }
            labelsJson.append("]");
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"labels\": ").append(labelsJson).append(", \"segmentation\": \"");
            for (int i = 0; i < features.length(); i++) {
                char c = features.charAt(i);
                switch (c) {
                    case '"': sb.append("\\\""); break;
                    case '\\': sb.append("\\\\"); break;
                    case '\n': sb.append("\\n"); break;
                    case '\r': sb.append("\\r"); break;
                    case '\t': sb.append("\\t"); break;
                    default:
                        if (c < 0x20) {
                            sb.append(String.format("\\u%04x", (int) c));
                        } else {
                            sb.append(c);
                        }
                }
            }
            sb.append("\"}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("zones".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            java.util.List<String> keys =
                    new java.util.ArrayList<>(doc.getLabeledBlocks().keySet());
            java.util.Collections.sort(keys);
            StringBuilder sb = new StringBuilder(1 << 20);
            sb.append("[");
            boolean firstZone = true;
            for (String key : keys) {
                java.util.Set<org.grobid.core.document.DocumentPiece> part = doc.getLabeledBlocks().get(key);
                if (part == null || part.isEmpty()) {
                    continue;
                }
                if (!firstZone) {
                    sb.append(",");
                }
                firstZone = false;
                sb.append("{\"label\": \"").append(key).append("\", \"pieces\": [");
                boolean firstPiece = true;
                for (org.grobid.core.document.DocumentPiece piece : part) {
                    if (!firstPiece) {
                        sb.append(",");
                    }
                    firstPiece = false;
                    sb.append("{\"block\": ").append(piece.getLeft().getBlockPtr())
                      .append(", \"start\": ").append(piece.getLeft().getTokenDocPos())
                      .append(", \"endBlock\": ").append(piece.getRight().getBlockPtr())
                      .append(", \"end\": ").append(piece.getRight().getTokenDocPos())
                      .append("}");
                }
                sb.append("]}");
            }            sb.append("]");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("references".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            java.util.SortedSet<org.grobid.core.document.DocumentPiece> refs =
                    doc.getDocumentPart(
                            org.grobid.core.engines.label.SegmentationLabels.REFERENCES);
            StringBuilder sb = new StringBuilder(1 << 22);
            if (refs == null || refs.isEmpty()) {
                sb.append("{\"references\": \"\", \"labels\": []}");
            } else {
                org.grobid.core.engines.EngineParsers parsers =
                        new org.grobid.core.engines.EngineParsers();
                org.grobid.core.engines.ReferenceSegmenterParser referenceSegmenterParser =
                        parsers.getReferenceSegmenterParser();
                org.apache.commons.lang3.tuple.Pair<String, List<LayoutToken>> featured =
                        org.grobid.core.engines.ReferenceSegmenterParser
                                .getReferencesSectionFeatured(doc, refs);
                String features = featured.getLeft();
                String labelled = referenceSegmenterParser.label(features);
                sb.append("{\"references\": \"");
                for (int i = 0; i < features.length(); i++) {
                    char c = features.charAt(i);
                    switch (c) {
                        case '"': sb.append("\\\""); break;
                        case '\\': sb.append("\\\\"); break;
                        case '\n': sb.append("\\n"); break;
                        case '\r': sb.append("\\r"); break;
                        case '\t': sb.append("\\t"); break;
                        default:
                            if (c < 0x20) {
                                sb.append(String.format("\\u%04x", (int) c));
                            } else {
                                sb.append(c);
                            }
                    }
                }
                sb.append("\", \"labels\": [");
                String[] lines = labelled.split("\n");
                for (int i = 0; i < lines.length; i++) {
                    String[] fields = lines[i].trim().split("\\s+");
                    if (i > 0) sb.append(",");
                    sb.append("\"").append(fields[fields.length - 1]).append("\"");
                }
                sb.append("], \"entries\": [");
                try {
                    java.lang.reflect.Method extract = org.grobid.core.engines.ReferenceSegmenterParser.class
                            .getDeclaredMethod("getExtractionResult", java.util.List.class, java.util.List.class);
                    extract.setAccessible(true);
                    java.util.List<?> entries = (java.util.List<?>) extract.invoke(
                            referenceSegmenterParser, featured.getRight(),
                            org.grobid.core.engines.tagging.GenericTaggerUtils
                                    .getTokensWithLabelsAndFeatures(labelled, false));
                    boolean firstEntry = true;
                    for (Object entryObject : entries) {
                        org.grobid.core.engines.citations.LabeledReferenceResult entry =
                                (org.grobid.core.engines.citations.LabeledReferenceResult) entryObject;
                        if (!firstEntry) sb.append(",");
                        firstEntry = false;
                        sb.append("{\"label\": ");
                        if (entry.getLabel() == null) {
                            sb.append("null");
                        } else {
                            sb.append(quote(entry.getLabel()));
                        }
                        sb.append(", \"text\": ").append(quote(entry.getReferenceText()));
                        sb.append(", \"tokens\": ").append(entry.getTokens() == null ? 0 : entry.getTokens().size());
                        sb.append(", \"boxes\": [");
                        java.util.List<org.grobid.core.layout.BoundingBox> boxes = entry.getCoordinates();
                        if (boxes != null) {
                            for (int bi = 0; bi < boxes.size(); bi++) {
                                org.grobid.core.layout.BoundingBox box = boxes.get(bi);
                                if (bi > 0) sb.append(",");
                                sb.append("[").append(box.getPage()).append(",")
                                  .append(box.getX()).append(",").append(box.getY()).append(",")
                                  .append(box.getWidth()).append(",").append(box.getHeight()).append("]");
                            }
                        }
                        sb.append("]}");
                    }
                } catch (Exception e) {
                    throw new IllegalStateException("cannot extract reference entries", e);
                }
                sb.append("]}");
            }
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("fulltextlabels".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            java.util.SortedSet<org.grobid.core.document.DocumentPiece> body =
                    doc.getDocumentPart(
                            org.grobid.core.engines.label.SegmentationLabels.BODY);
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            java.util.List<org.grobid.core.data.BibDataSet> refs =
                    parsers.getCitationParser().processingReferenceSection(
                            doc, parsers.getReferenceSegmenterParser(), 0);
            doc.setBibDataSets(refs);
            org.grobid.core.engines.FullTextParser fullTextParser =
                    new org.grobid.core.engines.FullTextParser(parsers);
            org.apache.commons.lang3.tuple.Pair<String,
                    org.grobid.core.layout.LayoutTokenization> featSeg =
                    org.grobid.core.engines.FullTextParser.getBodyTextFeatured(doc, body);
            String labelled = fullTextParser.label(featSeg.getLeft());
            java.nio.file.Files.write(
                    new File(outPath + ".features").toPath(),
                    featSeg.getLeft().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    labelled.getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("processshort".equals(mode)) {
            doc.produceStatistics();
            String[] range = new String(java.nio.file.Files.readAllBytes(
                    new File(refsPath).toPath()), java.nio.charset.StandardCharsets.UTF_8)
                    .trim().split("\\s+");
            int start = Integer.parseInt(range[0]);
            int end = Integer.parseInt(range[1]);
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            org.grobid.core.engines.FullTextParser fullTextParser =
                    new org.grobid.core.engines.FullTextParser(parsers);
            java.util.List<LayoutToken> slice =
                    doc.getTokenizations().subList(start, Math.min(end, doc.getTokenizations().size()));
            org.apache.commons.lang3.tuple.Pair<String, java.util.List<LayoutToken>> out =
                    fullTextParser.processShort(slice, doc);
            StringBuilder sb = new StringBuilder(1 << 20);
            sb.append("{\"labels\": ").append(quote(out.getLeft()))
                    .append(", \"tokens\": ").append(out.getRight().size())
                    .append(", \"text\": ").append(quote(
                            org.grobid.core.utilities.LayoutTokensUtil.toText(out.getRight())))
                    .append("}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("labelpost".equals(mode)) {
            String labelled = new String(java.nio.file.Files.readAllBytes(
                    new File(refsPath).toPath()), java.nio.charset.StandardCharsets.UTF_8);
            String fixed = org.grobid.core.utilities.LabelUtils
                    .postProcessFulltextFixInvalidTableOrFigure(labelled);
            String neutral = org.grobid.core.utilities.LabelUtils
                    .postProcessFullTextLabeledText(labelled);
            String fixedNeutral = org.grobid.core.utilities.LabelUtils
                    .postProcessFullTextLabeledText(fixed);
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"fixed\": ").append(quote(fixed))
                    .append(", \"neutral\": ").append(quote(neutral))
                    .append(", \"fixedNeutral\": ").append(quote(fixedNeutral))
                    .append("}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("fulltextcascade".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            java.util.SortedSet<org.grobid.core.document.DocumentPiece> body =
                    doc.getDocumentPart(
                            org.grobid.core.engines.label.SegmentationLabels.BODY);
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            org.grobid.core.engines.FullTextParser fullTextParser =
                    new org.grobid.core.engines.FullTextParser(parsers);
            org.apache.commons.lang3.tuple.Pair<String,
                    org.grobid.core.layout.LayoutTokenization> featSeg =
                    org.grobid.core.engines.FullTextParser.getBodyTextFeatured(doc, body);
            String labelled = fullTextParser.label(featSeg.getLeft());
            List<LayoutToken> bodyTokens = featSeg.getRight().getTokenization();

            java.lang.reflect.Method figMethod = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("processFigures", String.class, List.class);
            figMethod.setAccessible(true);
            @SuppressWarnings("unchecked")
            java.util.List<org.grobid.core.data.Figure> figures =
                    (java.util.List<org.grobid.core.data.Figure>) figMethod.invoke(
                            fullTextParser, labelled, bodyTokens);

            java.lang.reflect.Method tabMethod = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("processTables", String.class, List.class,
                            org.grobid.core.document.Document.class);
            tabMethod.setAccessible(true);
            @SuppressWarnings("unchecked")
            java.util.List<org.grobid.core.data.Table> tables =
                    (java.util.List<org.grobid.core.data.Table>) tabMethod.invoke(
                            fullTextParser, labelled, bodyTokens, doc);

            java.lang.reflect.Method eqMethod = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("processEquations", String.class, List.class);
            eqMethod.setAccessible(true);
            @SuppressWarnings("unchecked")
            java.util.List<org.grobid.core.data.Equation> equations =
                    (java.util.List<org.grobid.core.data.Equation>) eqMethod.invoke(
                            fullTextParser, labelled, bodyTokens);

            StringBuilder sb = new StringBuilder(1 << 20);
            sb.append("{\"figures\": [");
            for (int i = 0; i < figures.size(); i++) {
                org.grobid.core.data.Figure f = figures.get(i);
                if (i > 0) sb.append(",");
                sb.append("{\"id\": ").append(quote(f.getId()))
                        .append(", \"header\": ").append(quote(f.getHeader()))
                        .append(", \"caption\": ").append(quote(f.getCaption()))
                        .append(", \"content\": ").append(quote(f.getContent()))
                        .append(", \"label\": ").append(quote(f.getLabel()))
                        .append(", \"page\": ").append(f.getPage())
                        .append(", \"tokens\": ").append(f.getLayoutTokens().size())
                        .append("}");
            }
            sb.append("], \"tables\": [");
            for (int i = 0; i < tables.size(); i++) {
                org.grobid.core.data.Table t = tables.get(i);
                if (i > 0) sb.append(",");
                sb.append("{\"id\": ").append(quote(t.getId()))
                        .append(", \"header\": ").append(quote(t.getHeader()))
                        .append(", \"caption\": ").append(quote(t.getCaption()))
                        .append(", \"content\": ").append(quote(t.getContent()))
                        .append(", \"label\": ").append(quote(t.getLabel()))
                        .append(", \"note\": ").append(quote(t.getNote()))
                        .append(", \"page\": ").append(t.getPage())
                        .append(", \"tokens\": ").append(t.getLayoutTokens().size())
                        .append("}");
            }
            sb.append("], \"equations\": [");
            for (int i = 0; i < equations.size(); i++) {
                org.grobid.core.data.Equation e = equations.get(i);
                if (i > 0) sb.append(",");
                sb.append("{\"id\": ").append(quote(e.getId()))
                        .append(", \"content\": ").append(quote(e.getContent()))
                        .append(", \"label\": ").append(quote(e.getLabel()))
                        .append(", \"tokens\": ").append(e.getLayoutTokens().size())
                        .append("}");
            }
            sb.append("]}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("headertei".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            org.grobid.core.engines.HeaderParser headerParser =
                    new org.grobid.core.engines.HeaderParser(parsers);
            String tei = headerParser.processingHeaderSection(
                    org.grobid.core.engines.config.GrobidAnalysisConfig.defaultInstance(),
                    doc,
                    new org.grobid.core.data.BiblioItem(),
                    true);
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"tei\": \"").append(escape(tei)).append("\"}");            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("fulltext".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            java.util.SortedSet<org.grobid.core.document.DocumentPiece> body =
                    doc.getDocumentPart(
                            org.grobid.core.engines.label.SegmentationLabels.BODY);
            if (body == null || body.isEmpty()) {
                java.nio.file.Files.write(
                        new File(outPath).toPath(),
                        "{\"fulltext\": \"\", \"labels\": []}".getBytes(java.nio.charset.StandardCharsets.UTF_8));
                return;
            }
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            org.grobid.core.engines.FullTextParser fullTextParser =
                    new org.grobid.core.engines.FullTextParser(parsers);
            org.apache.commons.lang3.tuple.Pair<String,
                    org.grobid.core.layout.LayoutTokenization> featSeg =
                    org.grobid.core.engines.FullTextParser.getBodyTextFeatured(doc, body);
            String features = featSeg.getLeft();
            String labelled = fullTextParser.label(features);
            StringBuilder sb = new StringBuilder(1 << 24);
            sb.append("{\"fulltext\": \"");
            for (int i = 0; i < features.length(); i++) {
                char c = features.charAt(i);
                switch (c) {
                    case '"': sb.append("\\\""); break;
                    case '\\': sb.append("\\\\"); break;
                    case '\n': sb.append("\\n"); break;
                    case '\r': sb.append("\\r"); break;
                    case '\t': sb.append("\\t"); break;
                    default:
                        if (c < 0x20) {
                            sb.append(String.format("\\u%04x", (int) c));
                        } else {
                            sb.append(c);
                        }
                }
            }
            sb.append("\", \"labels\": [");
            String[] lines = labelled.split("\n");
            for (int i = 0; i < lines.length; i++) {
                String[] fields = lines[i].trim().split("\\s+");
                if (i > 0) sb.append(",");
                sb.append("\"").append(fields[fields.length - 1]).append("\"");
            }
            sb.append("]}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("fullteitei".equals(mode)) {
            java.lang.reflect.Field unsafeField =
                    sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
            unsafeField.setAccessible(true);
            sun.misc.Unsafe unsafe = (sun.misc.Unsafe) unsafeField.get(null);
            org.grobid.core.document.DocumentSource source =
                    (org.grobid.core.document.DocumentSource)
                            unsafe.allocateInstance(org.grobid.core.document.DocumentSource.class);
            source.setXmlFile(new File(altoPath));
            if (pdfPath != null) source.setPdfFile(new File(pdfPath));
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            Document full;
            if (System.getenv("GROBID_DUMP_JAVA_TRACE") != null) {
                org.grobid.core.engines.TracingFullTextParser parser =
                        new org.grobid.core.engines.TracingFullTextParser(parsers);
                full = parser.processing(source,
                        org.grobid.core.engines.config.GrobidAnalysisConfig.defaultInstance());
            } else {
                org.grobid.core.engines.FullTextParser parser =
                        new org.grobid.core.engines.FullTextParser(parsers);
                full = parser.processing(source,
                        org.grobid.core.engines.config.GrobidAnalysisConfig.defaultInstance());
            }
            if (System.getenv("GROBID_DUMP_JAVA_TRACE") != null) {
                java.nio.file.Files.write(new File(outPath + ".labels").toPath(),
                        (org.grobid.core.engines.TracingFullTextParser.LAST == null ? ""
                                : org.grobid.core.engines.TracingFullTextParser.LAST)
                                .getBytes(java.nio.charset.StandardCharsets.UTF_8));
                java.nio.file.Files.write(new File(outPath + ".labels_all").toPath(),
                        String.join("\n=====CALL=====\n",
                                org.grobid.core.engines.TracingFullTextParser.ALL)
                                .getBytes(java.nio.charset.StandardCharsets.UTF_8));
                java.nio.file.Files.write(new File(outPath + ".shorts").toPath(),
                        String.join("\n=====\n",
                                org.grobid.core.engines.TracingFullTextParser.SHORT_CALLS)
                                .getBytes(java.nio.charset.StandardCharsets.UTF_8));
            }
            Object matcher = full.getReferenceMarkerMatcher();
            if (matcher != null && System.getenv("GROBID_DUMP_JAVA_TRACE") != null) {
                try {
                    java.lang.reflect.Field af = matcher.getClass().getDeclaredField("allLabels");
                    af.setAccessible(true);
                    Object labels = af.get(matcher);
                    java.nio.file.Files.write(new File(outPath + ".refs").toPath(),
                            String.valueOf(labels).getBytes(java.nio.charset.StandardCharsets.UTF_8));
                } catch (Exception ignored) {
                }
            }
            if (System.getenv("GROBID_TRACE_JAVA_FIGS") != null) {
                System.err.println("FIGCOUNT " + full.getFigures().size());
                for (org.grobid.core.data.Figure f : full.getFigures()) {
                    System.err.println("FIG " + f.getHeader() + " | " + f.getCaption()
                            + " | complete=" + f.isCompleteForTEI());
                }
            }
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    (full.getTei() == null ? "" : full.getTei())
                            .getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("fulltextprocessed".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            java.util.SortedSet<org.grobid.core.document.DocumentPiece> body =
                    doc.getDocumentPart(
                            org.grobid.core.engines.label.SegmentationLabels.BODY);
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            org.grobid.core.engines.FullTextParser fullTextParser =
                    new org.grobid.core.engines.FullTextParser(parsers);
            org.apache.commons.lang3.tuple.Pair<String,
                    org.grobid.core.layout.LayoutTokenization> featSeg =
                    org.grobid.core.engines.FullTextParser.getBodyTextFeatured(doc, body);
            String labelled = fullTextParser.label(featSeg.getLeft());
            String afterFixInvalid =
                    org.grobid.core.utilities.LabelUtils.postProcessFulltextFixInvalidTableOrFigure(labelled);
            java.lang.reflect.Method processFigures = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("processFigures", String.class, List.class, int.class,
                            org.grobid.core.engines.config.GrobidAnalysisConfig.class);
            processFigures.setAccessible(true);
            @SuppressWarnings("unchecked")
            List<org.grobid.core.data.Figure> figures =
                    (List<org.grobid.core.data.Figure>) processFigures.invoke(fullTextParser,
                            afterFixInvalid, featSeg.getRight().getTokenization(), 0,
                            org.grobid.core.engines.config.GrobidAnalysisConfig.defaultInstance());
            doc.setFigures(figures);
            java.lang.reflect.Method fixFigures = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("fixFiguresLabellingResults", Document.class, String.class);
            fixFigures.setAccessible(true);
            String afterFixFigures = (String) fixFigures.invoke(null, doc, afterFixInvalid);
            java.lang.reflect.Method postCaptions = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("postProcessFigureCaptions", List.class, Document.class);
            postCaptions.setAccessible(true);
            postCaptions.invoke(fullTextParser, figures, doc);
            java.lang.reflect.Method getBadFigures = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("getBadFigures", List.class);
            getBadFigures.setAccessible(true);
            @SuppressWarnings("unchecked")
            List<org.grobid.core.data.Figure> bad =
                    (List<org.grobid.core.data.Figure>) getBadFigures.invoke(null, figures);
            long numberFigures = java.util.Arrays.stream(afterFixFigures.split("\n"))
                    .filter(r -> r.endsWith("I-<figure>")).count();
            java.lang.reflect.Method revert = org.grobid.core.engines.FullTextParser.class
                    .getDeclaredMethod("revertResultsForBadItems", List.class, String.class, boolean.class);
            revert.setAccessible(true);
            String afterRevert = (String) revert.invoke(null, bad, afterFixFigures,
                    figures.size() <= numberFigures);

            StringBuilder sb = new StringBuilder();
            sb.append("{\"stages\": {");
            sb.append("\"raw\": ").append(labelsJson(labelled)).append(", ");
            sb.append("\"fixInvalid\": ").append(labelsJson(afterFixInvalid)).append(", ");
            sb.append("\"fixFigures\": ").append(labelsJson(afterFixFigures)).append(", ");
            sb.append("\"revert\": ").append(labelsJson(afterRevert));
            sb.append("}, \"figures\": [");
            for (int i = 0; i < figures.size(); i++) {
                org.grobid.core.data.Figure f = figures.get(i);
                if (i > 0) sb.append(",");
                sb.append("{\"header\": ").append(quote(f.getHeader()))
                        .append(", \"label\": ").append(quote(f.getLabel()))
                        .append(", \"caption\": ").append(quote(f.getCaption()))
                        .append(", \"complete\": ").append(f.isCompleteForTEI())
                        .append(", \"layoutTokens\": ").append(f.getLayoutTokens().size())
                        .append(", \"xml\": ").append(quote(firstChars(
                                f.toTEI(org.grobid.core.engines.config.GrobidAnalysisConfig.defaultInstance(),
                                        doc, new org.grobid.core.document.TEIFormatter(doc, fullTextParser), null),
                                400)))
                        .append("}");
            }
            sb.append("], \"bad\": ").append(bad.size());
            org.grobid.core.document.TEIFormatter fmt =
                    new org.grobid.core.document.TEIFormatter(doc, fullTextParser);
            StringBuilder bodyTei = new StringBuilder();
            fmt.toTEIBody(bodyTei, afterRevert, new org.grobid.core.data.BiblioItem(),
                    doc.getBibDataSets(),
                    new org.grobid.core.layout.LayoutTokenization(featSeg.getRight().getTokenization()),
                    figures, null, null, null, doc,
                    org.grobid.core.engines.config.GrobidAnalysisConfig.defaultInstance());
            sb.append(", \"body\": ").append(quote(firstChars(bodyTei.toString(), 6000)));
            sb.append(", \"clusters\": [");
            org.grobid.core.tokenization.TaggingTokenClusteror clusteror =
                    new org.grobid.core.tokenization.TaggingTokenClusteror(
                            org.grobid.core.GrobidModels.FULLTEXT,
                            afterRevert, featSeg.getRight().getTokenization());
            boolean firstCluster = true;
            for (org.grobid.core.tokenization.TaggingTokenCluster cluster : clusteror.cluster()) {
                if (cluster == null) continue;
                String text = org.grobid.core.utilities.LayoutTokensUtil.normalizeText(
                        cluster.concatTokens());
                if (!text.contains("Figure") && !text.contains("Field-correlation")
                        && !text.contains("baryonic") && !text.contains("present treatment")
                        && !text.contains("Between the times")) continue;
                if (!firstCluster) sb.append(",");
                firstCluster = false;
                sb.append("{\"label\": ").append(quote(cluster.getTaggingLabel().getLabel()))
                        .append(", \"text\": ").append(quote(text)).append("}");
            }
            sb.append("]}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        if ("full".equals(mode)) {
            doc.produceStatistics();
            org.grobid.core.engines.Segmentation segmentation =
                    new org.grobid.core.engines.Segmentation();
            String segFeatures = segmentation.getAllLinesFeatured(doc);
            String segLabelled = segmentation.label(segFeatures);
            org.grobid.core.document.BasicStructureBuilder.generalResultSegmentation(
                    doc, segLabelled, doc.getTokenizations());
            java.util.SortedSet<org.grobid.core.document.DocumentPiece> headerPieces =
                    doc.getDocumentPart(
                            org.grobid.core.engines.label.SegmentationLabels.HEADER);
            if (headerPieces == null || headerPieces.isEmpty()) {
                throw new IllegalStateException("no <header> piece after segmentation");
            }
            org.grobid.core.engines.EngineParsers parsers =
                    new org.grobid.core.engines.EngineParsers();
            org.grobid.core.engines.HeaderParser headerParser =
                    new org.grobid.core.engines.HeaderParser(parsers);
            org.apache.commons.lang3.tuple.Pair<String, List<LayoutToken>> featured =
                    headerParser.getSectionHeaderFeatured(doc, headerPieces);
            String features = featured.getLeft();
            String labelled = headerParser.label(features);
            StringBuilder sb = new StringBuilder(1 << 22);
            sb.append("{\"headerFeatures\": \"");
            for (int i = 0; i < features.length(); i++) {
                char c = features.charAt(i);
                switch (c) {
                    case '"': sb.append("\\\""); break;
                    case '\\': sb.append("\\\\"); break;
                    case '\n': sb.append("\\n"); break;
                    case '\r': sb.append("\\r"); break;
                    case '\t': sb.append("\\t"); break;
                    default:
                        if (c < 0x20) {
                            sb.append(String.format("\\u%04x", (int) c));
                        } else {
                            sb.append(c);
                        }
                }
            }
            sb.append("\", \"headerLabels\": [");
            String[] lines = labelled.split("\n");
            for (int i = 0; i < lines.length; i++) {
                String[] fields = lines[i].trim().split("\\s+");
                if (i > 0) sb.append(",");
                sb.append("\"").append(fields[fields.length - 1]).append("\"");
            }
            sb.append("], \"headerPieces\": [");
            boolean firstPiece = true;
            for (org.grobid.core.document.DocumentPiece piece : headerPieces) {
                if (!firstPiece) sb.append(",");
                firstPiece = false;
                sb.append("{\"block\": ").append(piece.getLeft().getBlockPtr())
                  .append(", \"start\": ").append(piece.getLeft().getTokenDocPos())
                  .append(", \"endBlock\": ").append(piece.getRight().getBlockPtr())
                  .append(", \"end\": ").append(piece.getRight().getTokenDocPos())
                  .append("}");
            }
            sb.append("]}");
            java.nio.file.Files.write(
                    new File(outPath).toPath(),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            return;
        }

        // Right edge of the range. DocumentPointer rejects a token position that
        // sits before the block start, and pdfalto leaves blocks empty for
        // figures, so walk back to a block that holds tokens and clamp.
        int lastBlock = -1;
        int rightLocalPos = 0;
        for (int b = Math.min(maxBlocks, blocks.size()) - 1; b >= 0; b--) {
            List<LayoutToken> blockTokens = blocks.get(b).getTokens();
            if (blockTokens == null || blockTokens.isEmpty()) {
                continue;
            }
            lastBlock = b;
            rightLocalPos = Math.max(blockTokens.size() - 1, blocks.get(b).getStartToken());
            break;
        }
        if (lastBlock < 0) {
            throw new IllegalStateException("ALTO produced no block with tokens");
        }
        SortedSet<DocumentPiece> pieces = new TreeSet<>();
        pieces.add(new DocumentPiece(
                new DocumentPointer(doc, 0, 0),
                new DocumentPointer(doc, lastBlock, rightLocalPos)));

        EngineParsers parsers = new EngineParsers();
        HeaderParser headerParser = new HeaderParser(parsers);
        Pair<String, List<LayoutToken>> featured = headerParser.getSectionHeaderFeatured(doc, pieces);
        String features = featured.getLeft();
        String labelled = headerParser.label(features);

        StringBuilder json = new StringBuilder(1 << 22);
        json.append("{\n");
        json.append("  \"pages\": ").append(doc.getPages() == null ? 0 : doc.getPages().size()).append(",\n");
        json.append("  \"tokenizations\": ").append(doc.getTokenizations().size()).append(",\n");
        json.append("  \"blocks\": [\n");
        for (int b = 0; b < blocks.size(); b++) {
            Block block = blocks.get(b);
            json.append("    {\"index\": ").append(b)
                .append(", \"startToken\": ").append(block.getStartToken())
                .append(", \"endToken\": ").append(block.getEndToken())
                .append(", \"tokens\": [");
            List<LayoutToken> tokens = block.getTokens();
            if (tokens != null) {
                for (int t = 0; t < tokens.size(); t++) {
                    LayoutToken token = tokens.get(t);
                    if (t > 0) {
                        json.append(", ");
                    }
                    json.append("{\"text\": ").append(quote(token.getText()))
                        .append(", \"x\": ").append(fmt(token.getX()))
                        .append(", \"y\": ").append(fmt(token.getY()))
                        .append(", \"w\": ").append(fmt(token.getWidth()))
                        .append(", \"h\": ").append(fmt(token.getHeight()))
                        .append(", \"font\": ").append(quote(token.getFont()))
                        .append(", \"fontSize\": ").append(fmt(token.getFontSize()))
                        .append(", \"bold\": ").append(token.isBold() == Boolean.TRUE)
                        .append(", \"italic\": ").append(token.isItalic() == Boolean.TRUE)
                        .append("}");
                }
            }
            json.append("]}");
            if (b < blocks.size() - 1) {
                json.append(",");
            }
            json.append("\n");
        }
        json.append("  ],\n");
        json.append("  \"headerPieces\": [{\"left\": {\"blockPtr\": 0, \"tokenDocPos\": 0}, \"right\": {\"blockPtr\": ")
            .append(lastBlock)
            .append(", \"tokenDocPos\": ")
            .append(rightLocalPos)
            .append("}}],\n");
        json.append("  \"headerFeatures\": ").append(quote(features)).append(",\n");
        json.append("  \"headerLabels\": ").append(quote(labelled)).append("\n");
        json.append("}\n");

        try (PrintWriter writer = new PrintWriter(outPath, "UTF-8")) {
            writer.print(json);
        }
        System.out.println("wrote " + outPath + " (" + features.split("\n").length + " feature rows)");
    }

    private static String escape(String value) {
        if (value == null) return "";
        StringBuilder out = new StringBuilder(value.length() + 16);
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            switch (c) {
                case '"': out.append("\\\""); break;
                case '\\': out.append("\\\\"); break;
                case '\n': out.append("\\n"); break;
                case '\r': out.append("\\r"); break;
                case '\t': out.append("\\t"); break;
                default:
                    if (c < 0x20) out.append(String.format("\\u%04x", (int) c));
                    else out.append(c);
            }
        }
        return out.toString();
    }

    private static String fmt(double value) {
        if (Double.isNaN(value) || Double.isInfinite(value)) {
            return "0.0";
        }
        return String.format(Locale.ROOT, "%.6f", value);
    }

    private static String firstChars(String value, int limit) {
        if (value == null) {
            return null;
        }
        return value.length() <= limit ? value : value.substring(0, limit);
    }

    private static String labelsJson(String labelled) {
        java.util.List<String> out = new java.util.ArrayList<>();
        for (String line : labelled.split("\n")) {
            String[] fields = line.trim().split("\\s+");
            out.add(fields[fields.length - 1]);
        }
        return quoteList(out);
    }

    private static String quote(String value) {
        if (value == null) {
            return "null";
        }
        StringWriter out = new StringWriter(value.length() + 16);
        out.append('"');
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            switch (c) {
                case '"': out.append("\\\""); break;
                case '\\': out.append("\\\\"); break;
                case '\n': out.append("\\n"); break;
                case '\r': out.append("\\r"); break;
                case '\t': out.append("\\t"); break;
                case '\b': out.append("\\b"); break;
                case '\f': out.append("\\f"); break;
                default:
                    if (c < 0x20) {
                        out.append(String.format("\\u%04x", (int) c));
                    } else {
                        out.append(c);
                    }
            }
        }
        out.append('"');
        return out.toString();
    }

    private static String quoteList(java.util.List<String> values) {
        if (values == null) {
            return "null";
        }
        StringBuilder sb = new StringBuilder();
        sb.append("[");
        for (int i = 0; i < values.size(); i++) {
            if (i > 0) {
                sb.append(",");
            }
            sb.append(quote(values.get(i)));
        }
        sb.append("]");
        return sb.toString();
    }
}
