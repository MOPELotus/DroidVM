// Android 16 external/icu/icu4c/source/common/unicode/uvernum.h: ICU 76.1.
// Compare every ordered pair of printable ASCII strings of length 0..2,
// plus longer strings where late primary weights override early case.
import com.ibm.icu.text.CollationElementIterator;
import com.ibm.icu.text.Collator;
import com.ibm.icu.text.RuleBasedCollator;
import com.ibm.icu.text.UnicodeSet;
import com.ibm.icu.util.ULocale;
import java.io.BufferedOutputStream;
import java.io.DataOutputStream;
import java.util.ArrayList;
import java.util.List;

final class UnicodeOracle {
    public static void main(String[] args) throws Exception {
        RuleBasedCollator icu = (RuleBasedCollator)
                Collator.getInstance(new ULocale(args[0]));
        if (icu.getStrength() != Collator.TERTIARY || icu.getNumericCollation()
                || icu.isAlternateHandlingShifted() || icu.isCaseLevel() || icu.isUpperCaseFirst())
            throw new AssertionError("unexpected collator settings");
        if (args[1].equals("primary")) icu.setStrength(Collator.PRIMARY);
        UnicodeSet contractions = new UnicodeSet();
        icu.getContractionsAndExpansions(contractions, new UnicodeSet(), true);
        for (String s : contractions)
            if (s.chars().allMatch(ch -> ch >= 32 && ch <= 126))
                throw new AssertionError("ASCII contraction: " + s);

        DataOutputStream out = new DataOutputStream(new BufferedOutputStream(System.out));
        List<String> words = new ArrayList<>();
        words.add("");
        for (char ch = 32; ch <= 126; ch++) {
            String one = String.valueOf(ch);
            CollationElementIterator it = icu.getCollationElementIterator(one);
            int ce = it.next();
            if (CollationElementIterator.primaryOrder(ce) == 0
                    || CollationElementIterator.secondaryOrder(ce) != 5
                    || it.next() != CollationElementIterator.NULLORDER)
                throw new AssertionError("unexpected collation elements for " + ch);
            out.writeInt(ce);
            words.add(one);
            for (char next = 32; next <= 126; next++) words.add(one + next);
        }
        for (String stem : List.of("A", "a", "w", "W")) {
            String common = stem + "z.Z _!9".repeat(13);
            for (String suffix : List.of("", "-", "!", "W", "w", "Az", "aB", "aZ", "Ab"))
                words.add(common + suffix);
        }
        out.writeShort(words.size());
        for (String word : words) out.writeUTF(word);
        byte[] row = new byte[words.size()];
        for (String left : words) {
            for (int i = 0; i < row.length; i++)
                row[i] = (byte)(1 + Integer.signum(icu.compare(left, words.get(i))));
            out.write(row);
        }
        out.flush();
        if (System.out.checkError()) throw new AssertionError("incomplete output");
    }
}
